"""Local CTranslate2 worker. Only UTF-8 text travels through pipes."""
import re
import sys
from html import unescape
from importlib.util import module_from_spec, spec_from_file_location
from sentencepiece import SentencePieceProcessor

# Load only the extension whose path and hash were checked by the parent.
# Do not add the download directory to the Python module search path.
spec = spec_from_file_location("_ext", sys.argv[3])
runtime = module_from_spec(spec)
spec.loader.exec_module(runtime)
Translator = runtime.Translator

def bpe_functions(stream):
    """Argos subword-nmt 0.2 models. The source of every text model is English."""
    if stream.readline().strip() != "#version: 0.2":
        raise ValueError("Unsupported BPE format")
    ranks = {}
    for line in stream:
        pair = tuple(line.split())
        if len(pair) == 2:
            ranks.setdefault(pair, len(ranks))

    def encode(text):
        text = text.translate(str.maketrans("‘’“”–—", "''\"\"--"))
        # Common English speech, contractions, decimals, and punctuation.
        words = re.findall(r"\d+(?:[.,]\d+)+|'\w+|\w+(?:-\w+)*|\.{2,}|[^\w\s]", text)
        escape = str.maketrans({"&": "&amp;", "'": "&apos;", '"': "&quot;",
                                "|": "&#124;", "[": "&#91;", "]": "&#93;"})
        output = []
        for word in words:
            symbols = list(word.translate(escape))
            symbols[-1] += "</w>"
            while len(symbols) > 1:
                pair = min(zip(symbols, symbols[1:]),
                           key=lambda p: ranks.get(p, len(ranks)))
                if pair not in ranks:
                    break
                merged = []
                i = 0
                while i < len(symbols):
                    if i + 1 < len(symbols) and (symbols[i], symbols[i+1]) == pair:
                        merged.append(symbols[i] + symbols[i+1])
                        i += 2
                    else:
                        merged.append(symbols[i])
                        i += 1
                symbols = merged
            output.extend(piece + "@@" for piece in symbols[:-1])
            output.append(symbols[-1].removesuffix("</w>"))
        return output

    def decode(tokens):
        text = unescape(" ".join(tokens).replace("@@ ", "").removesuffix("@@"))
        text = re.sub(r"\s+([,.!?%:;)\]])", r"\1", text)
        return re.sub(r"([(\[])\s+", r"\1", text)

    return encode, decode


# The parent passes a code from the frozen manifest and resolves the model
# directory. A language code is never interpolated into a file path here.
target = sys.argv[1]
if not re.fullmatch("[a-z]{2}", target):
    raise ValueError("Invalid target")
folder = sys.argv[2] + "/"
model = Translator(folder + "model", device="cpu", compute_type="int8",
                   inter_threads=1, intra_threads=4)
# Windows user profiles can contain non-ASCII characters. Let Python open
# the path with its Unicode APIs instead of SentencePiece's narrow file API.
if target in ("cs", "da", "hu", "id", "lt", "pl"):
    with open(folder + "bpe.model", encoding="utf-8") as vocabulary:
        encode, decode = bpe_functions(vocabulary)
else:
    with open(folder + "sentencepiece.model", "rb") as vocabulary:
        sp = SentencePieceProcessor(model_proto=vocabulary.read())

    def encode(part):
        return sp.encode(part, out_type=str)

    def decode(tokens):
        return "".join(tokens).replace("▁", " ")
text = sys.stdin.buffer.read(2049).decode("utf-8").strip()
if not text or len(text.encode()) > 2048:
    raise ValueError("Invalid input")
# Some decoders stop after the first sentence. Batch separate
# utterances in order. The Chinese model benefits from adjacent context.
parts = [text] if target in ("zh", "zt") else re.split(r"(?<=[.!?])\s+", text)
if len(parts) > 24:
    raise ValueError("Too many sentences")
inputs = [encode(p) for p in parts]
results = model.translate_batch(inputs, beam_size=3, max_input_length=512,
                                max_decoding_length=240, disable_unk=True)
sentences = []
for source, item in zip(parts, results, strict=True):
    line = decode(item.hypotheses[0]).strip()
    if not line or "<unk>" in line or len(line) > 1024:
        raise ValueError("Empty or invalid translation")
    # The Swahili model can translate both "on the left" and "on the
    # right" as "upande wa kulia". Only correct a single explicit location.
    # A remaining count ("two players left") or mixed directions don't qualify.
    if (target == "sw" and re.search(r"\bon the left\b", source, re.I)
            and len(re.findall(r"\b(?:left|right)\b", source, re.I)) == 1
            and len(re.findall(r"\b(?:kushoto|kulia)\b", line, re.I)) == 1):
        line = re.sub(r"\b(upande wa )kulia\b", r"\1kushoto", line, flags=re.I)
    sentences.append(line)
out = " ".join(sentences).encode("utf-8")
if len(out) > 1400:
    raise ValueError("Translation too long")
sys.stdout.buffer.write(out)
