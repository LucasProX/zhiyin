//! The short path matches a complete utterance. No substring matching, guessed
//! homophones, lost negations or inferred enemy counts. Unrecognized speech
//! continues through the full translator.
fn normalize(text: &str) -> Option<String> {
    if text.is_empty() || text.len() > 192 {
        return None;
    }
    let mut result = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '，' | ',' | '。' | '.' | '！' | '!' | ' ' | '、' | '\t' => {}
            '1' => result.push('一'),
            '2' => result.push('两'),
            '3' => result.push('三'),
            '4' => result.push('四'),
            '5' => result.push('五'),
            '一'..='龥' => result.push(ch),
            _ => return None,
        }
    }
    Some(result)
}
pub(crate) fn compatible_retry(original: &str, retry: &str) -> bool {
    if match_phrase(retry).is_none() {
        return false;
    }
    let (Some(a), Some(b)) = (normalize(original), normalize(retry)) else {
        return false;
    };
    // Preserve all explicit facts already heard. The alternate cannot supply
    // a direction, numeral or negation absent from the original.
    let facts = |s: &str| {
        s.chars()
            .filter(|v| "没不别无左右前后上下零一二两三四五六七八九十".contains(*v))
            .collect::<String>()
    };
    let same_len = a.chars().count() == b.chars().count();
    same_len
        && facts(&a) == facts(&b)
        && a.chars().zip(b.chars()).filter(|(a, b)| a != b).count() <= 2
}

pub(crate) fn match_phrase(text: &str) -> Option<String> {
    let text = normalize(text)?;
    let phrase = match text.as_str() {
        "左边有两个人我们一起过去" => "Two on the left. Let's go together.",
        "右边有两个人我们一起过去" => "Two on the right. Let's go together.",
        "小心右边右边有一个狙击手" | "右边有狙击手" | "右边有一个狙击手" => {
            "Sniper on the right. Watch out!"
        }
        "小心左边左边有一个狙击手" | "左边有狙击手" | "左边有一个狙击手" => {
            "Sniper on the left. Watch out!"
        }
        "敌人在一楼" => "Enemy on the first floor.",
        "敌人在二楼" | "敌人在两楼" => "Enemy on the second floor.",
        "敌人在三楼" => "Enemy on the third floor.",
        "敌人在四楼" => "Enemy on the fourth floor.",
        "敌人在五楼" => "Enemy on the fifth floor.",
        "有脚步" | "有脚步声" | "脚步声" | "听到脚步声了" | "我听到脚步声了" => {
            "I hear footsteps."
        }
        "脚步声在右边" | "右边有脚步声" => "Footsteps on the right.",
        "脚步声在左边" | "左边有脚步声" => "Footsteps on the left.",
        "我没有听到脚步声" | "我没听到脚步声" => "I don't hear any footsteps.",
        "我需要治疗" | "我需要回血" | "帮我加血" => "I need healing.",
        "我倒了" | "我被击倒了" => "I'm down.",
        "我倒了快来救我" | "我倒了救我" => "I'm down. Come revive me!",
        "我没倒" | "我没有倒" => "I'm still up.",
        "我没倒还有血" => "I'm still up. I have some health left.",
        "快来救我" | "救我" | "来救我" => "Come help me!",
        "别救我" | "不要救我" => "Don't revive me.",
        "掩护我" | "帮我掩护" => "Cover me!",
        "我没子弹了掩护我" | "我没有子弹了掩护我" => "I'm out of ammo. Cover me!",
        "我没子弹了" | "我没有子弹了" => "I'm out of ammo.",
        "我在换弹" | "换弹中" => "Reloading.",
        "别冲先撤退" | "别冲先撤" => "Don't push. Fall back!",
        "别冲" | "不要冲" => "Don't push.",
        "先撤退" | "快撤" | "撤退" => "Fall back!",
        "守住这里等队友" => "Hold here. Wait for our teammates.",
        "别打是队友" | "别开枪是队友" => "Don't shoot. That's a teammate!",
        "走吧我们去下一个地方" => "Let's move to the next spot.",
        "没事我听错了" => "Never mind. I misheard.",
        "他们在拆包" | "对面在拆包" | "敌人在拆包" => "They're defusing the bomb.",
        "他们没在拆包" | "他们没有在拆包" => "They're not defusing the bomb.",
        "我在拆包" => "I'm defusing the bomb.",
        "我去拆包" => "I'll defuse the bomb.",
        "别拆包" | "不要拆包" => "Don't defuse the bomb.",
        "快拆包" | "拆包" => "Defuse the bomb!",
        "他们在下包" | "对面在下包" => "They're planting the bomb.",
        "我去下包" => "I'll plant the bomb.",
        "我在下包" => "I'm planting the bomb.",
        "别下包" | "不要下包" => "Don't plant the bomb.",
        "我去扔个烟雾弹" | "我扔烟" | "我封烟" => "I'll throw a smoke grenade.",
        "小心闪光弹" | "小心闪" => "Watch out for the flash!",
        "我扔闪了" => "Throwing a flash!",
        "我在你后面" => "I'm behind you.",
        "跟着我" | "跟我走" => "Follow me.",
        "我去左边" => "I'll go left.",
        "我去右边" => "I'll go right.",
        _ => return directional(&text),
    };
    Some(phrase.into())
}

fn directional(text: &str) -> Option<String> {
    for (zh, en) in [
        ("左边", "on the left"),
        ("右边", "on the right"),
        ("前面", "up ahead"),
        ("后面", "behind us"),
        ("楼上", "upstairs"),
        ("楼下", "downstairs"),
    ] {
        if let Some(rest) = text.strip_prefix(zh) {
            if rest == "没有敌人" {
                return Some(format!("No enemies {en}."));
            }
            if rest == "有敌人" {
                return Some(format!("Enemy {en}."));
            }
            if matches!(rest, "没人" | "没有人") {
                return Some(format!("No one {en}."));
            }
            if rest == "有人" {
                return Some(format!("Someone {en}."));
            }
            let number = rest.strip_prefix('有').unwrap_or(rest);
            for (zh_count, en_count) in [
                ("一", "One"),
                ("两", "Two"),
                ("二", "Two"),
                ("三", "Three"),
                ("四", "Four"),
                ("五", "Five"),
            ] {
                if let Some(object) = number.strip_prefix(zh_count) {
                    if matches!(object, "个人" | "人" | "个") {
                        return Some(format!("{en_count} {en}."));
                    }
                    if matches!(object, "个敌人" | "名敌人") {
                        let noun = if zh_count == "一" {
                            "enemy"
                        } else {
                            "enemies"
                        };
                        return Some(format!("{en_count} {noun} {en}."));
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directions_and_counts_are_never_invented() {
        assert_eq!(match_phrase("左边，有2个人！").unwrap(), "Two on the left.");
        assert_eq!(
            match_phrase("前面有三个敌人。").unwrap(),
            "Three enemies up ahead."
        );
        assert_eq!(
            match_phrase("敌人在2楼。").unwrap(),
            "Enemy on the second floor."
        );
        assert_eq!(match_phrase("右边没人").unwrap(), "No one on the right.");
        for t in [
            "坐干没人",
            "右脚步声",
            "又感两个人",
            "我到了快来救我",
            "他们可能在拆包",
            "是右边两个人吗",
            "左边没有两个人",
            "我不是说快撤",
            "别叫我去下包",
            "快拆包？",
            "有脚步声吗",
            "右边两个人，左边一个",
            "右边12个人",
            "左边1.5个人",
        ] {
            assert_eq!(match_phrase(t), None, "{t}");
        }
    }
    #[test]
    fn retry_rejects_a_reversed_direction_or_a_lost_negative() {
        assert!(compatible_retry("我没倒还有写。", "我没倒，还有血。"));
        assert!(compatible_retry(
            "小心右敢右敢有一个狙击手",
            "小心右边右边有一个狙击手"
        ));
        assert!(!compatible_retry("坐干没人", "左边没人"));
        assert!(!compatible_retry("右边有两个人", "左边有两个人"));
        assert!(!compatible_retry("敌人在三楼", "敌人在二楼"));
        assert!(!compatible_retry("别拆包", "快拆包"));
        assert!(!compatible_retry("我没倒", "我倒了"));
    }
    #[test]
    fn no_substring_trigger_or_inverted_game_instruction() {
        for (input, expect) in [
            ("他们在拆包。", "They're defusing the bomb."),
            ("别拆包！", "Don't defuse the bomb."),
            ("我去下包", "I'll plant the bomb."),
            ("我没倒", "I'm still up."),
            ("我倒了", "I'm down."),
            ("我没听到脚步声", "I don't hear any footsteps."),
            ("脚步声在右边", "Footsteps on the right."),
        ] {
            assert_eq!(match_phrase(input).as_deref(), Some(expect));
        }
    }
}
