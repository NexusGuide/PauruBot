//! Extract only the recognized product and version from a subscription fetch.
const APPS: &[&str] = &[
    "v2ray",
    "xray",
    "hiddify",
    "streisand",
    "shadowrocket",
    "sing-box",
    "singbox",
    "clash",
    "mihomo",
    "stash",
    "nekobox",
    "nekoray",
    "foxray",
    "v2box",
    "karing",
    "happ",
    "quantumult",
    "surge",
    "loon",
    "outline",
    "npv",
    "fair",
    "exclave",
    "husi",
    "throne",
];

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b".+_-".contains(&byte)
}
pub fn client_app(agent: &str) -> Option<String> {
    let end = agent
        .char_indices()
        .nth(300)
        .map_or(agent.len(), |(i, _)| i);
    let text = &agent[..end];
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && i - start < 32 && word(bytes[i]) {
            i += 1;
        }
        let name = &text[start..i];
        let recognized = APPS.iter().any(|a| lower[start..i].contains(a));
        if bytes.get(i) == Some(&b'/') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            i += 1;
            let version = i;
            while i < bytes.len() && i - version < 16 && word(bytes[i]) {
                i += 1;
            }
            if recognized {
                return Some(
                    format!("{name} {}", &text[version..i])
                        .chars()
                        .take(48)
                        .collect(),
                );
            }
        } else if recognized {
            return Some(name.to_owned());
        }
    }
    APPS.iter()
        .filter_map(|a| lower.find(a).map(|i| (i, a.len())))
        .min()
        .map(|(i, n)| text[i..i + n].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn product_only() {
        for (raw, expected) in [
            ("v2rayNG/1.9.1", "v2rayNG 1.9.1"),
            (
                "HiddifyNext/2.5.7 (android) like ClashMeta",
                "HiddifyNext 2.5.7",
            ),
            (
                "Happ/3.2.1/Android/12/Samsung SM-A515F/abcdef",
                "Happ 3.2.1",
            ),
            (
                "ClashMetaForAndroid/2.10.1.Meta",
                "ClashMetaForAndroid 2.10.1.Meta",
            ),
            ("Mozilla/5.0 (Windows NT 10.0) sing-box 1.9", "sing-box"),
            ("برنامه Streisand", "Streisand"),
        ] {
            assert_eq!(client_app(raw).as_deref(), Some(expected));
        }
        assert_eq!(client_app("Mozilla/5.0 (Windows NT 10.0)"), None);
        assert_eq!(client_app(&format!("{} Happ/1", "ب".repeat(300))), None);
        assert_eq!(
            client_app(&format!("v2ray{}/1", "x".repeat(200)))
                .unwrap()
                .len(),
            32
        );
    }
}
