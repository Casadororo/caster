//! The rubric file, `specialists/<id>/proof/rubric.toml` (docs/design/specialists.md §7.6): the binary questions a
//! reviewer answers from evidence, as `[[item]]` tables (`id`, `question`, `severity`, and an optional `golden`, a
//! path under the specialist's `proof/` directory such as `golden/g2.png`).
//!
//! Its whole format and its lint come with the rubric's own change; [`goldens`] reads only what the reviewer's
//! evidence copy needs (§7.4): the goldens the items name. Every other key is left alone, and so is an `[[item]]`
//! without a `golden`.

use crate::FormatError;

/// The largest rubric a reader takes: 256 KiB, as an exam.
pub const RUBRIC_MAX_BYTES: u64 = 256 * 1024;

/// The path of the specialist `id`'s rubric: `specialists/<id>/proof/rubric.toml`.
pub fn rubric_path(id: &str) -> String {
    format!("specialists/{id}/proof/rubric.toml")
}

/// Whether `p` is a plain relative path a golden may be, the same file on every system: `/`-separated parts, at most
/// 400 characters, no backslash, colon, `<>"|?*` or control character, and each part [`part_ok`].
pub fn golden_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 400
        && !p.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
        && !p.chars().any(char::is_control)
        && p.split('/').all(part_ok)
}

/// A path part every file system takes as written: not empty, `.` or `..`, no trailing dot or space, and no Windows
/// device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`, `LPT1`-`LPT9`, with any extension).
fn part_ok(part: &str) -> bool {
    if part.is_empty() || part == "." || part == ".." || part.ends_with(['.', ' ']) {
        return false;
    }
    let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_uppercase();
    let numbered =
        stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit();
    !numbered && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
}

/// The goldens a rubric's items name, in item order, each once. A text that is no TOML, an `item` that is no array
/// of tables, or a `golden` that is no string or not [`golden_ok`] is an error: a golden the rubric names is part of
/// what the reviewer judges against.
pub fn goldens(text: &str) -> Result<Vec<String>, FormatError> {
    let table: toml::Table = toml::from_str(text).map_err(|e| FormatError::Syntax {
        line: e.span().map_or(1, |s| {
            u32::try_from(text[..s.start.min(text.len())].lines().count().max(1)).unwrap_or(1)
        }),
        message: e.message().trim().to_string(),
    })?;
    let Some(items) = table.get("item") else {
        return Ok(Vec::new());
    };
    let items = items
        .as_array()
        .ok_or_else(|| FormatError::Invalid("`item` is not an array of tables ([[item]])".into()))?;
    let mut out: Vec<String> = Vec::new();
    for (n, item) in items.iter().enumerate() {
        let item = item
            .as_table()
            .ok_or_else(|| FormatError::Invalid(format!("item {} is not a table", n + 1)))?;
        let Some(golden) = item.get("golden") else {
            continue;
        };
        let golden = golden
            .as_str()
            .filter(|g| golden_ok(g))
            .ok_or_else(|| FormatError::Invalid(format!("item {}: `golden` is not a plain relative path", n + 1)))?;
        if !out.iter().any(|g| g == golden) {
            out.push(golden.to_string());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rubric_goldens_are_read_in_item_order_once() {
        let text = "[[item]]\nid = \"r1\"\nquestion = \"Is the edge visible?\"\nseverity = \"must\"\n\
                    golden = \"golden/a.png\"\n\n[[item]]\nid = \"r2\"\nquestion = \"Plain?\"\n\n\
                    [[item]]\nid = \"r3\"\ngolden = \"golden/sub/b.png\"\n\n[[item]]\ngolden = \"golden/a.png\"\n";
        assert_eq!(goldens(text).unwrap(), ["golden/a.png", "golden/sub/b.png"]);
        assert_eq!(goldens("").unwrap(), Vec::<String>::new());
        assert_eq!(goldens("[other]\nx = 1\n").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn rubric_golden_that_leaves_the_proof_dir_is_an_error() {
        for bad in [
            "../canon/charter.md",
            "/etc/passwd",
            "golden//a.png",
            "golden/./a.png",
            "C:/a.png",
            "golden\\\\a.png",
            "",
            "golden/CON",
            "golden/nul.png",
            "golden/com7.txt",
            "golden/a.png.",
            "golden/a.png ",
            "golden/a?.png",
        ] {
            let text = format!("[[item]]\ngolden = {}\n", serde_json::to_string(bad).unwrap());
            assert!(goldens(&text).is_err(), "{bad}");
        }
        for good in ["golden/console.png", "golden/com10.png", "golden/sub/a.b.png"] {
            assert!(golden_ok(good), "{good}");
        }
        assert!(goldens("[[item]]\ngolden = 3\n").is_err());
        assert!(goldens("item = \"x\"\n").is_err());
        assert!(goldens("item = [1]\n").is_err());
        assert!(matches!(goldens("[[item]\n"), Err(FormatError::Syntax { .. })));
    }
}
