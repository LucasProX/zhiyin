"""Local CTranslate2 worker. Only UTF-8 text travels through pipes."""
import re
import sys
from importlib.util import module_from_spec, spec_from_file_location
from sentencepiece import SentencePieceProcessor

# Load only the extension whose path and hash were checked by the parent.
# Do not add the download directory to the Python module search path.
spec = spec_from_file_location("_ext", sys.argv[3])
runtime = module_from_spec(spec)
spec.loader.exec_module(runtime)
Translator = runtime.Translator

target = sys.argv[1]
if target not in ("es", "zh"):
    raise ValueError("Unsupported target")
folder = sys.argv[2] + "/"
model = Translator(folder + "model", device="cpu", compute_type="int8",
                   inter_threads=1, intra_threads=4)
# Windows user profiles can contain non-ASCII characters. Let Python open
# the path with its Unicode APIs instead of SentencePiece's narrow file API.
with open(folder + "sentencepiece.model", "rb") as vocabulary:
    sp = SentencePieceProcessor(model_proto=vocabulary.read())
text = sys.stdin.buffer.read(2049).decode("utf-8").strip()
if not text or len(text.encode()) > 2048:
    raise ValueError("Invalid input")
# The Spanish decoder can stop after the first sentence. Batch separate
# utterances in order. The Chinese model benefits from adjacent context.
parts = re.split(r"(?<=[.!?])\s+", text) if target == "es" else [text]
if len(parts) > 24:
    raise ValueError("Too many sentences")
inputs = [sp.encode(p, out_type=str) for p in parts]
results = model.translate_batch(inputs, beam_size=3, max_input_length=512,
                                max_decoding_length=240, disable_unk=True)
sentences = []
for item in results:
    line = "".join(item.hypotheses[0]).replace("▁", " ").strip()
    if not line or "<unk>" in line or len(line) > 1024:
        raise ValueError("Empty or invalid translation")
    sentences.append(line)
out = " ".join(sentences).encode("utf-8")
if len(out) > 1400:
    raise ValueError("Translation too long")
sys.stdout.buffer.write(out)
