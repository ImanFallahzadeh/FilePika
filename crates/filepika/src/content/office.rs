use super::*;
use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

fn xml(s: &str) -> Option<Document<'_>> {
    Document::parse_with_options(
        s,
        ParsingOptions {
            nodes_limit: 300_000,
            ..Default::default()
        },
    )
    .ok()
}
fn runs(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.has_tag_name("t"))
        .filter_map(|n| n.text())
        .collect()
}
pub(super) fn read(data: Vec<u8>, excel: bool, control: &Control) -> Option<String> {
    let mut zip = ZipArchive::new(Cursor::new(data)).ok()?;
    if zip.len() > 4096 {
        return None;
    }
    let sheets: Vec<_> = zip
        .file_names()
        .flatten()
        .filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .map(|n| n.into_owned())
        .collect();
    let mut budget = MAX_INPUT;
    let mut part = |name: &str| -> Option<String> {
        let file = zip.by_name(name).ok()?;
        if file.size() > budget as u64 {
            return None;
        }
        let mut text = String::new();
        file.take(budget as u64 + 1)
            .read_to_string(&mut text)
            .ok()?;
        budget = budget.checked_sub(text.len())?;
        Some(text)
    };
    let mut out = String::new();
    if !excel {
        let s = part("word/document.xml")?;
        for n in xml(&s)?.descendants() {
            if n.has_tag_name("t") {
                out.push_str(n.text().unwrap_or_default())
            }
            if ["p", "tab", "br"].iter().any(|&tag| n.has_tag_name(tag)) {
                out.push(' ')
            }
            if out.len() >= MAX_TEXT {
                break;
            }
        }
    } else {
        let mut shared = vec![];
        if let Some(s) = part("xl/sharedStrings.xml") {
            for n in xml(&s)?.descendants().filter(|n| n.has_tag_name("si")) {
                shared.push(runs(n));
            }
        }
        for name in sheets {
            if control.cancelled() {
                return None;
            }
            let s = part(&name)?;
            for c in xml(&s)?.descendants().filter(|n| n.has_tag_name("c")) {
                let value = c
                    .children()
                    .find(|n| n.has_tag_name("v"))
                    .and_then(|n| n.text())
                    .unwrap_or_default();
                match c.attribute("t") {
                    Some("s") => {
                        if let Some(text) = value.parse::<usize>().ok().and_then(|i| shared.get(i))
                        {
                            out.push_str(text)
                        }
                    }
                    Some("inlineStr") => out.push_str(&runs(c)),
                    _ => out.push_str(value),
                }
                out.push(' ');
                if out.len() >= MAX_TEXT {
                    return Some(out);
                }
            }
        }
    }
    Some(out)
}
