"""Generate the local, hash-pinned VITS catalog with Python 3.10+ and curl.

Run from the project root. Only audited release assets are accepted. Model
content stays under .local and is not included with the app or source tree.
"""
import concurrent.futures
import hashlib
import json
from pathlib import Path
import os
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / ".local" / "poly-voice"
BASE = "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/"
# language, release archive stem, byte count, independently pinned archive SHA-256
SOURCES = [
    ("ar", "vits-piper-ar_JO-kareem-medium-int8", 20968771, "215910431BBE8236B77242B19D869A4EDA6073E9CD424BEC45B6D4A59A790D82"),
    ("bg", "vits-coqui-bg-cv", 67042012, "FA690D739E2F1E331261A1372D12C726D1F9AC58874BF3CBC4DFD8C95D8C4606"),
    ("bn", "vits-coqui-bn-custom_female", 108053596, "A03292D7DA03650E892BB1989B40DC2C62574C0D6C34C8BEF185FBB3151417A1"),
    ("ca", "vits-piper-ca_ES-upc_ona-medium-int8", 21037706, "3DF5CD549D74C9D38267DFBB68B7F919F63D4351D778733B99D4A21BE5567CB4"),
    ("cs", "vits-piper-cs_CZ-jirka-medium-int8", 21002417, "45377B35CE823EAAC5D76A5530B48FB5AD386A4E07DB6FF36AA7C417D6BD0A6D"),
    ("da", "vits-piper-da_DK-talesyntese-medium-int8", 21025554, "83C5B433E97C86109D659D7ADCFC865BDF5BC570BAA1E1CE8357F4FBF7346A7E"),
    ("de", "vits-piper-de_DE-thorsten-medium-int8", 20949833, "07E240B7B9C1FC9211D5A69512F8CBE11B3286C2ED79C15C076AC6ED427FDF13"),
    ("el", "vits-piper-el_GR-rapunzelina-low-int8", 21090546, "1FBAB58D6380DDA2A392EF531DE89E8D1202D2DCA804DB7EBCFF5BE2B30C823A"),
    ("et", "vits-coqui-et-cv", 67065273, "85FDBCFC518C5A0FC8543206F9C241E211212556351942D0AA6728F721B184CE"),
    ("eu", "vits-piper-eu_ES-antton-medium-int8", 20969706, "42DEF23D4A0C94180E02DF9D2183595E8875D1B8EBD678AEDD0B909A74E2C011"),
    ("fa", "vits-piper-fa_IR-amir-medium-int8", 20666906, "B79DBF0B6B9629A36FD541BFDA83817EC12E2697557D87B918638445971EAC46"),
    ("fi", "vits-piper-fi_FI-harri-medium-int8", 20984753, "B69B4C4465787DD4B9778D16B812ED7577A4051551CD87B88E0762309499C3C5"),
    ("fr", "vits-piper-fr_FR-siwis-medium-int8", 20914888, "3909CFF9B3CFD4820C66AA13BF554315C82E34899C161F0B446ECE372BC4B5EC"),
    ("ga", "vits-coqui-ga-cv", 67043776, "947A130BB347D8FFD775514642F8C8948D96411AB6E7AA1A4A41C3147C2B6253"),
    ("hi", "vits-piper-hi_IN-rohan-medium-int8", 21064499, "B306822FE16516D3C882E070A7205D781524BD9E8F2D121C3DA3E504AFE20E05"),
    ("hu", "vits-piper-hu_HU-anna-medium-int8", 21113090, "23F9E9FD59AE28FE04796C84079ED1BCF474E1BD35B97C55447FCC3C4E5E42E1"),
    ("id", "vits-piper-id_ID-news_tts-medium-int8", 21046435, "D7315F6BF6B61E75CC4397A934B3372FD7A8223BCCB96ED817F7283649EEBD89"),
    ("it", "vits-piper-it_IT-paola-medium-int8", 21143212, "2B975ED305391C056944A4DDE67EE754DD824099503A860295BB4C1D724662D8"),
    ("ko", "vits-mimic3-ko_KO-kss_low", 66838474, "F015D1D15A52ED00D6FE22757C5EF4A74283C53DAF829C838FA5C22616ED789C"),
    ("lt", "vits-piper-lt_LT-ingute-medium-int8", 21151839, "18005F548A35BA886A8C98D33D335626ACC7A6A9406D97014310774E181C8813"),
    ("lv", "vits-piper-lv_LV-aivars-medium-int8", 20990634, "33D6906F054406856D6EF0F89B01FDC2648F273322129A989B10EA7A04523F42"),
    ("nl", "vits-piper-nl_NL-ronnie-medium-int8", 21158108, "EB16022C9C8EE48B75DC833E8A8B04E08730929EA68CDE9B67E2DC712F988978"),
    ("no", "vits-piper-no_NO-talesyntese-medium-int8", 21072816, "DE0FC89178FABF0636554AF8AE131B4DFE034866458BB7DAA7026EE0D0D8D2F7"),
    ("pl", "vits-piper-pl_PL-gosia-medium-int8", 21109262, "72ACAC4C4B031725C41A61B3AF0314A3D30E1EC2CD83EE410EA5F9E6D2D9D4FB"),
    ("pt", "vits-piper-pt_PT-tugao-medium-int8", 21253211, "8F4C5E4A5994D0D1A2C10FB3035631ADD0460EA5C776F5EA40D3D6051140DBC3"),
    ("ro", "vits-piper-ro_RO-mihai-medium-int8", 21081899, "1F41B684FB4640D1B79F750F1581647F8737B24FF5DAF8D7C5FD5AD6D1761499"),
    ("sk", "vits-piper-sk_SK-lili-medium-int8", 21281868, "5ADC2AC5AF88630CF305DA68BA9CFD656E4B72E7F8C7D2DEB2F641EF1D740096"),
    ("sl", "vits-piper-sl_SI-artur-medium-int8", 21404286, "073E747F6D23DB2C67B62230B2FE6FD5E72CA9F89651D5329A4BDD0B43C2BD05"),
    ("sq", "vits-piper-sq_AL-edon-medium-int8", 21272475, "B951FC1866256DC0258ABF9844FB0A3A8263615056E65DDBD6B766676816DD26"),
    ("sv", "vits-piper-sv_SE-lisa-medium-int8", 21122674, "8197EB923BD25B7801E594733FE4945F4CC86D7148339E696A3EB8758FC7162A"),
    ("sw", "vits-piper-sw_CD-lanfrica-medium-int8", 21082704, "EEE0EDA5A850E21169EBD79105A914D95D4AA34CCCC49B417F071F05A0E2FA45"),
    ("th", "vits-mms-tha", 107763751, "E774F69A873806D5BE445F107E72C9B3BD828188E1D5002F8ECE8886D5528FA5"),
    ("tr", "vits-piper-tr_TR-fettah-medium-int8", 21186168, "4374BFDABB88ADA0F3EDF9BD46EACF1C5391A8A93BDCE364196495891E5BC323"),
    ("uk", "vits-piper-uk_UA-lada-x_low-int8", 13332976, "5BA331EC01C811D605951C30AD7F9F57DFE87AAAEFB9295C83012867DB14A91A"),
    ("ur", "vits-piper-ur_PK-fasih-medium-int8", 21167855, "5B4481D8FD03B849F9C9B7B484A51B34014CA7308C2AABD7F0F2688ED8721234"),
    ("vi", "vits-piper-vi_VN-vais1000-medium-int8", 21574925, "60E8B82A27CFB9BFA527F5789F0879D02EC73A7397659973B937C823C326D5DD"),
]

HEADER = """// Generated by tools/generate-voices.py. Download only the selected voice.
pub(crate) struct VoicePack {
    pub(crate) code: &'static str,
    pub(crate) rate: u32,
    pub(crate) id: &'static str,
    pub(crate) url: &'static str,
    pub(crate) bytes: u64,
    pub(crate) sha: &'static str,
    pub(crate) prefix: &'static str,
    pub(crate) notices: &'static [&'static str],
    pub(crate) pins: &'static [(&'static str, u64, &'static str)],
}

#[rustfmt::skip]
pub(crate) static VOICES: &[VoicePack] = &[
"""
COMMON = (
    "tokens.txt", "espeak-ng-data/en_dict", "espeak-ng-data/intonations",
    "espeak-ng-data/phondata", "espeak-ng-data/phonindex", "espeak-ng-data/phontab",
    "espeak-ng-data/lang/gmw/en", "espeak-ng-data/lang/gmw/en-US"
)


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as source:
        while chunk := source.read(1024 * 1024):
            h.update(chunk)
    return h.hexdigest().upper()


def require(ok, message):
    if not ok:
        raise ValueError(message)


def fetch(name, size, sha):
    archive = CACHE / name
    if not archive.exists():
        with tempfile.TemporaryDirectory(dir=CACHE) as temp:
            staged = Path(temp) / name
            subprocess.run([
                "curl", "--disable", "--fail", "--location", "--silent", "--show-error",
                "--proto", "=https", "--proto-redir", "=https", "--retry", "2",
                "--connect-timeout", "20", "--max-time", "600", "--max-filesize", str(size),
                "--output", str(staged), "--url", BASE + name
            ], check=True)
            require(staged.stat().st_size == size and digest(staged) == sha, name)
            staged.rename(archive)
    require(archive.stat().st_size == size and digest(archive) == sha, name)
    return archive


def voice(spec):
    code, prefix, size, sha = spec
    archive = fetch(prefix + ".tar.bz2", size, sha)
    # Never extract tar paths. Read regular files into memory, then write the
    # fixed, validated member allowlist into a directory under the local cache.
    blobs = {}
    with tarfile.open(archive, mode="r|bz2") as tf:
        for item in tf:
            if not item.isfile():
                continue
            require(item.name.startswith(prefix + "/"), item.name)
            name = item.name[len(prefix) + 1:]
            require(name not in blobs and not ({"", ".", ".."} & set(name.split("/")))
                    and ":" not in name and "\\" not in name, name)
            blobs[name] = tf.extractfile(item).read()
    models = [name for name in blobs if name.endswith(".onnx")]
    require(len(models) == 1, prefix)
    model = models[0]
    if prefix.startswith(("vits-mms-", "vits-coqui-")):
        cfg = json.loads(blobs["config.json"])
        rate = cfg["data"]["sampling_rate"] if code == "th" else cfg["audio"]["sample_rate"]
        require(rate in {16000, 22050}, prefix)
        pins = [model, "tokens.txt"]
        notices = [k for k in ("config.json", "README.md", "language_ids.json", "speaker_ids.json") if k in blobs]
        return emit(code, prefix, size, sha, rate, blobs, pins, notices)
    cfg = json.loads(blobs[model + ".json"])
    if prefix.startswith("vits-mimic3-"):
        require(code == "ko" and cfg["audio"]["sample_rate"] == 22050, prefix)
        pins = [model, "espeak-ng-data/ko_dict", "espeak-ng-data/lang/ko", *COMMON]
        return emit(code, prefix, size, sha, 22050, blobs, pins, ["README.md", model+".json"])
    rate = cfg["audio"]["sample_rate"]
    require(rate in {16000, 22050} and cfg["num_speakers"] >= 1, prefix)
    language = cfg["espeak"]["voice"]
    require(language == {"no": "nb"}.get(code, code), prefix)
    langs = [n for n in blobs if n.startswith("espeak-ng-data/lang/") and n.endswith("/"+language)]
    require(len(langs) == 1, prefix)
    dictionary = language
    for line in blobs[langs[0]].decode("utf8").splitlines():
        if line.startswith("dictionary "):
            dictionary = line.split()[1]
    pins = [model, "espeak-ng-data/"+dictionary+"_dict", langs[0], *COMMON]
    notices = sorted(k for k in blobs if "/" not in k and k not in pins)
    require("MODEL_CARD" in notices and model+".json" in notices, prefix)
    return emit(code, prefix, size, sha, rate, blobs, pins, notices)


def emit(code, prefix, size, sha, rate, blobs, pins, notices):
    key = f"poly-{code}-{sha[:8].lower()}"
    out = CACHE / "ready" / key
    pin_lines = []
    for name in pins + notices:
        blob = blobs[name]
        require(len(blob) > 0, name)
        path = out / name
        path.parent.mkdir(exist_ok=True, parents=True)
        if path.exists():
            require(path.read_bytes() == blob, f"Local file changed: {path}")
        else:
            with path.open("xb") as dst:
                dst.write(blob)
        if name in pins:
            pin_lines.append(f'            ("{name}", {len(blob)}, "{hashlib.sha256(blob).hexdigest().upper()}"),\n')
    return f"""    VoicePack {{
        code: "{code}", rate: {rate}, id: "{key}",
        url: "{BASE}{prefix}.tar.bz2",
        bytes: {size}, sha: "{sha}",
        prefix: "{prefix}",
        notices: &{json.dumps(notices)},
        pins: &[
{''.join(pin_lines)}        ],
    }},
"""


if __name__ == "__main__":
    CACHE.mkdir(parents=True, exist_ok=True)
    require(len({a[0] for a in SOURCES}) == len(SOURCES), "Duplicate language")
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        data = HEADER + "".join(pool.map(voice, sorted(SOURCES))) + "];\n"
    destination = ROOT / "src" / "catalog_voices.rs"
    temp = destination.with_suffix(".rs.tmp")
    temp.write_text(data, encoding="utf8", newline="\n")
    os.replace(temp, destination)
    print("Validated", len(SOURCES), "voices and wrote", destination)
