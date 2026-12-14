//! A preview builds a single declarative SwiftUI view in an empty synthetic
//! project. It never runs an Xcode build phase, a package plugin, code in a
//! workspace, or an existing simulator. Inputs are reconstructed from a
//! closed vocabulary. No arbitrary source is passed to a compiler.
#[cfg(any(target_os = "macos", test))]
use super::INVALID;

pub(crate) const UNSUPPORTED: &str = "Preview needs one SwiftUI View with literal Text, stacks and simple modifiers. Only the approved preview format can be rendered.";
pub(crate) const UNAVAILABLE: &str = "The isolated SwiftUI preview could not run. Check Xcode and the iOS simulator runtime on this Mac.";

#[cfg(target_os = "macos")]
mod apple;

pub(crate) fn available() -> bool {
    cfg!(target_os = "macos") && std::path::Path::new("/usr/bin/xcrun").exists()
}

pub(crate) async fn render(source: &str) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "macos")]
    {
        apple::render(&view(source).map_err(|_| UNSUPPORTED)?).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = source;
        Err(UNAVAILABLE.into())
    }
}

#[cfg(any(target_os = "macos", test))]
fn view(source: &str) -> Result<String, String> {
    use regex::Regex;
    use std::fmt::Write as _;
    use std::sync::LazyLock;

    // Each line is a literal Text, an arrangement or an allowed modifier.
    // Keep compiler work bounded as well as what the result can do.
    static DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\Astruct [A-Za-z][A-Za-z0-9_]{0,63}: View \{\z")
            .expect("constant view pattern")
    });
    static TEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\AText\("([^"\\\p{C}]+)"\)\z"#).expect("constant text pattern")
    });
    static STACK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A([VH])Stack(?:\((?:alignment: \.(leading|center|trailing|top|bottom), )?spacing: ([0-9]{1,2})\))? \{\z").expect("constant stack pattern")
    });
    static PAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A\.padding\((?:\.(vertical|horizontal|top|bottom|leading|trailing), )?([0-9]{1,2})\)\z").expect("constant padding pattern")
    });
    static FONT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\A\.font\(\.(largeTitle|title|title2|title3|headline|subheadline|body|callout|caption|caption2|footnote)\)\z").expect("constant font pattern")
    });

    if source.len() > 8192 {
        return Err(INVALID.into());
    }
    let mut lines = source.lines().map(str::trim).filter(|s| !s.is_empty());
    if lines.next() != Some("import SwiftUI")
        || !lines.next().is_some_and(|l| DECLARATION.is_match(l))
        || lines.next() != Some("var body: some View {")
    {
        return Err(INVALID.into());
    }
    let mut body = String::new();
    let mut depth = 0;
    let mut count = 0;
    let mut text = 0;
    for l in lines.by_ref() {
        count += 1;
        if count > 48 {
            return Err(INVALID.into());
        }
        if l == "}" {
            if depth == 0 {
                break;
            }
            depth -= 1;
            body.push_str("}\n");
        } else if let Some(captures) = STACK.captures(l) {
            depth += 1;
            if depth > 4 {
                return Err(INVALID.into());
            }
            body.push_str(if &captures[1] == "V" {
                "VStack"
            } else {
                "HStack"
            });
            if let Some(spacing) = captures.get(3) {
                body.push('(');
                if let Some(alignment) = captures.get(2) {
                    let _ = write!(body, "alignment: .{}, ", alignment.as_str());
                }
                let _ = write!(body, "spacing: {})", spacing.as_str());
            }
            body.push_str(" {\n");
        } else if let Some(captures) = TEXT.captures(l) {
            text += 1;
            if text > 16 || captures[1].chars().count() > 240 {
                return Err(INVALID.into());
            }
            // Re-encode as scalars. Text can never interpolate Swift.
            body.push_str("Text(verbatim: \"");
            for ch in captures[1].chars() {
                let _ = write!(body, "\\u{{{:x}}}", ch as u32);
            }
            body.push_str("\")\n");
        } else if let Some(captures) = PAD.captures(l) {
            body.push_str(".padding(");
            if let Some(edge) = captures.get(1) {
                let _ = write!(body, ".{}, ", edge.as_str());
            }
            let _ = writeln!(body, "{})", &captures[2]);
        } else if let Some(captures) = FONT.captures(l) {
            let _ = writeln!(body, ".font(.{})", &captures[1]);
        } else if matches!(
            l,
            "Spacer()"
                | "Divider()"
                | ".bold()"
                | ".italic()"
                | ".foregroundStyle(.secondary)"
                | ".foregroundStyle(.primary)"
                | ".foregroundStyle(.mint)"
                | ".frame(maxWidth: .infinity, alignment: .leading)"
        ) {
            body.push_str(l);
            body.push('\n');
        } else {
            return Err(INVALID.into());
        }
    }
    if text == 0 || depth != 0 || lines.next() != Some("}") || lines.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(format!(
        "import SwiftUI\n@main struct LocalPreview: App {{\nvar body: some Scene {{ WindowGroup {{ VStack(alignment: .leading, spacing: 0) {{\n{body}\n}}.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading).task {{\ntry? await Task.sleep(nanoseconds: 650_000_000)\nlet url = URL.documentsDirectory.appending(path: \"rendered\")\ntry? Data([1]).write(to: url, options: .atomic)\n}} }} }}\n}}\n"
    ))
}

#[cfg(test)]
pub(crate) const SAMPLE: &str = include_str!("../../../../examples/desk-preview/Header.swift");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_declarative_layout_and_literal_text_survive() {
        let view8 = view(SAMPLE).unwrap();
        assert!(view8.contains(".padding(8)"));
        let view16 = view(&SAMPLE.replace(".padding(8)", ".padding(16)")).unwrap();
        assert_eq!(view8.replace(".padding(8)", ".padding(16)"), view16);
        for extra in [
            "import Foundation",
            "Text(\"\\(example)\")",
            "Text(\"ok\"); other()",
            ".onAppear { other() }",
            "Label(\"more\", systemImage: \"sun\")",
            "#if DEBUG",
            ".padding(1000)",
            "Text(\"bad\u{202e}\")",
        ] {
            assert!(
                view(&SAMPLE.replace(".padding(8)", extra)).is_err(),
                "{extra}"
            );
        }
        assert!(view(&format!("{SAMPLE}\nimport WidgetKit")).is_err());
        assert!(view(&SAMPLE.repeat(100)).is_err());
        assert!(view(&SAMPLE.replace("Your team", &"a".repeat(241))).is_err());
    }
}
