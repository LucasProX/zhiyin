//! Whisper small (multilingual) has 99 language tokens. A target also needs
//! a real text decoder and a speaker. Keep input-only languages selectable.
use crate::packs::Component;
use serde_json::{json, Value};

pub(crate) struct Language {
    pub code: &'static str,
    pub name: &'static str,
    pub native: &'static str,
    pub example: &'static str,
}
macro_rules! languages {
    ($(($code:literal, $name:literal, $native:literal, $example:literal)),* $(,)?) => {
        pub(crate) const ALL: &[Language] = &[$(Language{code:$code, name:$name, native:$native, example:$example}),*];
    };
}

languages! {
    ("zh", "中文", "普通话", "左边有两个人，我们一起过去。"),
    ("en", "英语", "English", "There are two people on the left. Let's go together."),
    ("es", "西班牙语", "Español", "Hay dos personas a la izquierda. Necesito ayuda."),
    ("ru", "俄语", "Русский", "Я вижу двух человек слева. Мне нужна помощь."),
    ("ja", "日语", "日本語", "左に二人います。一緒に行きましょう。"),
    ("ko", "韩语", "한국어", "왼쪽에 두 명이 있습니다. 함께 갑시다."),
    ("fr", "法语", "Français", "Il y a deux personnes à gauche. Allons-y ensemble."),
    ("de", "德语", "Deutsch", "Links sind zwei Personen. Gehen wir zusammen."),
    ("it", "意大利语", "Italiano", "Ci sono due persone a sinistra. Andiamo insieme."),
    ("pt", "葡萄牙语", "Português", "Há duas pessoas à esquerda. Vamos juntos."),
    ("nl", "荷兰语", "Nederlands", "Er zijn twee mensen aan de linkerkant. Laten we samen gaan."),
    ("ar", "阿拉伯语", "العربية", "هناك شخصان على اليسار. لنذهب معًا."),
    ("tr", "土耳其语", "Türkçe", "Solda iki kişi var. Birlikte gidelim."),
    ("hi", "印地语", "हिन्दी", "बाईं ओर दो लोग हैं। चलो साथ चलते हैं।"),
    ("th", "泰语", "ไทย", "มีสองคนอยู่ทางซ้าย ไปด้วยกันเถอะ"),
    ("vi", "越南语", "Tiếng Việt", "Có hai người ở bên trái. Chúng ta cùng đi nhé."),
    ("id", "印度尼西亚语", "Bahasa Indonesia", "Ada dua orang di sebelah kiri. Ayo pergi bersama."),
    ("ms", "马来语", "Bahasa Melayu", "Ada dua orang di sebelah kiri. Mari pergi bersama."),
    ("pl", "波兰语", "Polski", "Po lewej są dwie osoby. Chodźmy razem."),
    ("uk", "乌克兰语", "Українська", "Ліворуч двоє людей. Ходімо разом."),
    ("sv", "瑞典语", "Svenska", "Det är två personer till vänster. Vi går tillsammans."),
    ("da", "丹麦语", "Dansk", "Der er to personer til venstre. Lad os gå sammen."),
    ("no", "挪威语", "Norsk", "Det er to personer til venstre. La oss gå sammen."),
    ("fi", "芬兰语", "Suomi", "Vasemmalla on kaksi ihmistä. Mennään yhdessä."),
    ("cs", "捷克语", "Čeština", "Vlevo jsou dva lidé. Pojďme spolu."),
    ("el", "希腊语", "Ελληνικά", "Υπάρχουν δύο άτομα στα αριστερά. Πάμε μαζί."),
    ("he", "希伯来语", "עברית", "יש שני אנשים משמאל. בוא נלך ביחד."),
    ("fa", "波斯语", "فارسی", "دو نفر سمت چپ هستند. با هم برویم."),
    ("ur", "乌尔都语", "اردو", "بائیں طرف دو لوگ ہیں۔ چلو ساتھ چلتے ہیں۔"),
    ("hu", "匈牙利语", "Magyar", "Két ember van a bal oldalon. Menjünk együtt."),
    ("ro", "罗马尼亚语", "Română", "Sunt două persoane la stânga. Să mergem împreună."),
    ("bg", "保加利亚语", "Български", "Отляво има двама души. Да вървим заедно."),
    ("ca", "加泰罗尼亚语", "Català", "Hi ha dues persones a l'esquerra. Anem junts."),
    ("eu", "巴斯克语", "Euskara", "Ezkerrean bi pertsona daude. Goazen elkarrekin."),
    ("sq", "阿尔巴尼亚语", "Shqip", "Ka dy njerëz në të majtë. Le të shkojmë bashkë."),
    ("lt", "立陶宛语", "Lietuvių", "Kairėje yra du žmonės. Eikime kartu."),
    ("lv", "拉脱维亚语", "Latviešu", "Pa kreisi ir divi cilvēki. Iesim kopā."),
    ("sk", "斯洛伐克语", "Slovenčina", "Vľavo sú dvaja ľudia. Poďme spolu."),
    ("sl", "斯洛文尼亚语", "Slovenščina", "Na levi sta dve osebi. Pojdimo skupaj."),
    ("sw", "斯瓦希里语", "Kiswahili", "Kuna watu wawili upande wa kushoto. Twende pamoja."),
    ("az", "阿塞拜疆语", "Azərbaycanca", "Solda iki nəfər var. Birlikdə gedək."),
    ("bn", "孟加拉语", "বাংলা", "বাঁ পাশে দুজন মানুষ আছে। চল একসঙ্গে যাই।"),
    ("et", "爱沙尼亚语", "Eesti", "Vasakul on kaks inimest. Lähme koos."),
    ("gl", "加利西亚语", "Galego", "Hai dúas persoas á esquerda. Imos xuntos."),
    ("tl", "菲律宾语", "Tagalog", "May dalawang tao sa kaliwa. Sabay tayong pumunta."),
    ("af", "南非荷兰语", "Afrikaans", ""),
    ("am", "阿姆哈拉语", "አማርኛ", ""),
    ("as", "阿萨姆语", "অসমীয়া", ""),
    ("ba", "巴什基尔语", "Башҡортса", ""),
    ("be", "白俄罗斯语", "Беларуская", ""),
    ("bo", "藏语", "བོད་སྐད་", ""),
    ("br", "布列塔尼语", "Brezhoneg", ""),
    ("bs", "波斯尼亚语", "Bosanski", ""),
    ("cy", "威尔士语", "Cymraeg", ""),
    ("fo", "法罗语", "Føroyskt", ""),
    ("gu", "古吉拉特语", "ગુજરાતી", ""),
    ("ha", "豪萨语", "Hausa", ""),
    ("haw", "夏威夷语", "ʻŌlelo Hawaiʻi", ""),
    ("hr", "克罗地亚语", "Hrvatski", ""),
    ("ht", "海地克里奥尔语", "Kreyòl ayisyen", ""),
    ("hy", "亚美尼亚语", "Հայերեն", ""),
    ("is", "冰岛语", "Íslenska", ""),
    ("jw", "爪哇语", "Basa Jawa", ""),
    ("ka", "格鲁吉亚语", "ქართული", ""),
    ("kk", "哈萨克语", "Қазақша", ""),
    ("km", "高棉语", "ខ្មែរ", ""),
    ("kn", "卡纳达语", "ಕನ್ನಡ", ""),
    ("la", "拉丁语", "Latina", ""),
    ("lb", "卢森堡语", "Lëtzebuergesch", ""),
    ("ln", "林加拉语", "Lingála", ""),
    ("lo", "老挝语", "ລາວ", ""),
    ("mg", "马达加斯加语", "Malagasy", ""),
    ("mi", "毛利语", "Māori", ""),
    ("mk", "马其顿语", "Македонски", ""),
    ("ml", "马拉雅拉姆语", "മലയാളം", ""),
    ("mn", "蒙古语", "Монгол", ""),
    ("mr", "马拉地语", "मराठी", ""),
    ("mt", "马耳他语", "Malti", ""),
    ("my", "缅甸语", "မြန်မာ", ""),
    ("ne", "尼泊尔语", "नेपाली", ""),
    ("nn", "新挪威语", "Nynorsk", ""),
    ("oc", "奥克语", "Occitan", ""),
    ("pa", "旁遮普语", "ਪੰਜਾਬੀ", ""),
    ("ps", "普什图语", "پښتو", ""),
    ("sa", "梵语", "संस्कृतम्", ""),
    ("sd", "信德语", "سنڌي", ""),
    ("si", "僧伽罗语", "සිංහල", ""),
    ("sn", "绍纳语", "ChiShona", ""),
    ("so", "索马里语", "Soomaali", ""),
    ("sr", "塞尔维亚语", "Српски", ""),
    ("su", "巽他语", "Basa Sunda", ""),
    ("ta", "泰米尔语", "தமிழ்", ""),
    ("te", "泰卢固语", "తెలుగు", ""),
    ("tg", "塔吉克语", "Тоҷикӣ", ""),
    ("tk", "土库曼语", "Türkmençe", ""),
    ("tt", "鞑靼语", "Татарча", ""),
    ("uz", "乌兹别克语", "Oʻzbekcha", ""),
    ("yi", "意第绪语", "ייִדיש", ""),
    ("yo", "约鲁巴语", "Yorùbá", ""),
    ("ga", "爱尔兰语", "Gaeilge", "Tá beirt ar chlé. Téimis le chéile."),
}

pub(crate) fn find(code: &str) -> Option<&'static Language> {
    ALL.iter().find(|entry| entry.code == code)
}
pub(crate) fn input(code: &str) -> bool {
    code != "ga" && find(code).is_some()
}
pub(crate) fn name(code: &str) -> &'static str {
    find(code).map_or("所选语言", |e| e.name)
}
pub(crate) fn system(code: &str) -> bool {
    matches!(code, "ja" | "ko" | "th" | "he" | "ms" | "bg") && Component::voice(code).is_none()
}
pub(crate) fn output(code: &str) -> bool {
    matches!(code, "en" | "zh")
        || (Component::text(code).is_some() && (Component::voice(code).is_some() || system(code)))
}
pub(crate) fn supports_personal(code: &str) -> bool {
    Component::personal(code).is_some() && output(code)
}
pub(crate) fn describe(installed: &[String]) -> Value {
    Value::Array(
        ALL.iter()
            .filter(|l| input(l.code) || output(l.code))
            .map(|l| {
                let output = output(l.code);
                let builtin = matches!(l.code, "en" | "zh");
                let system = system(l.code);
                json!({"code":l.code, "name":l.name, "native":l.native,"input":input(l.code),
            "personal":supports_personal(l.code), "output":output, "system":system || builtin,
            "installed":!system || installed.iter().any(|s|s==l.code),
            "example":if output {l.example} else {""}})
            })
            .collect(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_direction_is_backed_by_a_real_engine() {
        let mut codes = std::collections::HashSet::new();
        assert_eq!(ALL.iter().filter(|l| input(l.code)).count(), 99);
        assert_eq!(ALL.iter().filter(|l| output(l.code)).count(), 43);
        let matched: Vec<_> = ALL
            .iter()
            .filter(|l| supports_personal(l.code))
            .map(|l| l.code)
            .collect();
        assert_eq!(matched, ["en", "es", "fr", "de", "it", "pt", "nl"]);
        for l in ALL {
            assert!(codes.insert(l.code));
            assert!(!l.name.is_empty() && !l.native.is_empty());
            if output(l.code) {
                assert!(!l.example.is_empty(), "{}", l.code);
                if !matches!(l.code, "zh" | "en") {
                    assert!(Component::text(l.code).is_some());
                    assert!(Component::voice(l.code).is_some() || system(l.code));
                }
            }
            for other in ALL {
                assert_eq!(
                    crate::languages::Pair::parse(other.code, l.code).is_some(),
                    input(other.code) && output(l.code) && l.code != other.code
                );
            }
        }
        assert!(!output("unknown"));
        assert!(!supports_personal("ru") && !supports_personal("zh"));
    }
}
