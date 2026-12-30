//! Offline query translation and extractive document analysis. No model downloads or services.
use crate::content::Extractor;
use filepika_core::{
    operations::Control,
    search::{Query, is_link},
};
use jiff::{ToSpan, civil::Date};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const LIMIT: usize = 12;

pub fn translate(input: &str, today: Date) -> Result<String, &'static str> {
    if input.len() > 1024 {
        return Err("Shorten the search to 1,024 bytes.");
    }
    let mut query = Vec::new();
    let mut extensions = Vec::new();
    let lower = input.trim().trim_end_matches('?').to_lowercase();
    static SIZES: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\b(larger than|bigger than|over|smaller than|under|less than)\s+(\d+)\s*(gib|mib|kib|gb|mb|kb|b)\b").unwrap()
    });
    let text = SIZES.replace_all(&lower, |c: &regex::Captures| {
        format!(
            "size:{}{}{}",
            if matches!(&c[1], "under" | "smaller than" | "less than") {
                "<"
            } else {
                ">"
            },
            &c[2],
            &c[3]
        )
    });
    let mut words = text.split_whitespace().peekable();
    let date_error = "Use a valid date or a range such as last 7 days.";
    while let Some(word) = words.next() {
        let exts = match word {
            "show" | "find" | "me" | "my" | "all" | "files" | "file" | "from" | "the" | "and"
            | "or" | "modified" | "named" | "called" | "please" | "with" | "involving" => continue,
            "photos" | "pictures" | "images" => "jpg,jpeg,png,heic,webp,tiff,gif,avif,bmp",
            "videos" | "movies" => "mp4,mov,mkv,webm,avi,m4v",
            "music" | "audio" | "songs" => "mp3,wav,flac,ogg,m4a,aac,opus",
            "documents" => "pdf,doc,docx,txt,md,odt,rtf",
            "archives" => "zip,tar,gz,7z,rar,xz",
            "spreadsheets" => "xlsx,xls,csv,ods",
            "pdfs" => "pdf",
            "pdf" | "docx" | "xlsx" | "csv" | "txt" | "png" | "jpg" | "mp4" | "mp3" | "zip" => word,
            "in" | "inside" | "tagged" | "before" | "after" | "since" => {
                let value = words.next().ok_or("A folder, tag or date is missing.")?;
                let key = match word {
                    "in" | "inside" => "path",
                    "tagged" => "tag",
                    "since" => "after",
                    _ => word,
                };
                query.push(format!("{key}:{value}"));
                continue;
            }
            "this" | "last" if matches!(words.peek(), Some(&"week" | &"month")) => {
                let month = words.next() == Some("month");
                let boundary = if month {
                    today.first_of_month()
                } else {
                    today
                        .checked_sub((today.weekday().to_monday_one_offset() - 1).days())
                        .map_err(|_| date_error)?
                };
                let (start, end) = if word == "last" {
                    (
                        boundary
                            .checked_sub(if month { 1.month() } else { 7.days() })
                            .map_err(|_| date_error)?,
                        boundary,
                    )
                } else {
                    (boundary, today.tomorrow().map_err(|_| date_error)?)
                };
                query.push(format!("after:{start} before:{end}"));
                continue;
            }
            "today" | "yesterday" | "last" => {
                let start = match word {
                    "last" => {
                        let n = words
                            .next()
                            .and_then(|s| s.parse::<i32>().ok())
                            .filter(|n| (1..=36500).contains(n))
                            .ok_or(date_error)?;
                        if !matches!(words.next(), Some("day" | "days")) {
                            return Err(date_error);
                        }
                        today.checked_sub((n - 1).days()).map_err(|_| date_error)?
                    }
                    "yesterday" => today.yesterday().map_err(|_| date_error)?,
                    _ => today,
                };
                query.push(format!("after:{start}"));
                let end = if word == "yesterday" {
                    today
                } else {
                    today.tomorrow().map_err(|_| date_error)?
                };
                query.push(format!("before:{end}"));
                continue;
            }
            _ => {
                query.push(word.to_owned());
                continue;
            }
        };
        for ext in exts.split(',') {
            if !extensions.contains(&ext) {
                extensions.push(ext)
            }
        }
    }
    if !extensions.is_empty() {
        query.push(format!("ext:{}", extensions.join(",")));
    }
    if query.is_empty() {
        return Err("Describe a filename, file type, folder, size or date.");
    }
    let result = query.join(" ");
    Query::parse(&result)?;
    Ok(result)
}

pub struct Insight {
    pub path: PathBuf,
    pub category: &'static str,
    pub suggestion: Option<String>,
    pub summary: String,
    pub has_passage: bool,
}

fn terms(text: &str) -> Vec<String> {
    const STOP: &str = "a an and are as at be by can do does for from has have how in is it its of on or our that the this to was were what when where who why will with you your";
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() <= 64 && s.chars().count() >= 2)
        .map(str::to_lowercase)
        .filter(|s| !STOP.split_whitespace().any(|w| s == w))
        .take(80)
        .collect()
}

// Rank a bounded sentence graph using TextRank. Keep excerpts in source order.
fn excerpts(text: &str, question: &str) -> (String, Vec<String>) {
    let mut sentences = Vec::new();
    let mut seen = BTreeSet::new();
    let focus: BTreeSet<_> = terms(question).into_iter().collect();
    // Reserve half the graph for passages further into a document when asking a question.
    let baseline = if focus.is_empty() { 128 } else { 64 };
    'scan: for line in text.split_inclusive(['.', '!', '?', '\n', '。', '؟']) {
        let mut remaining = line.trim();
        while !remaining.is_empty() {
            let mut end = remaining
                .char_indices()
                .nth(400)
                .map_or(remaining.len(), |(i, _)| i);
            if end < remaining.len()
                && let Some(space) = remaining[..end].rfind(char::is_whitespace)
                && space > end / 2
            {
                end = space;
            }
            let snippet: String = remaining[..end]
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            remaining = remaining[end..].trim_start();
            let words: BTreeSet<_> = terms(&snippet).into_iter().collect();
            if words.is_empty() || (sentences.len() >= baseline && words.is_disjoint(&focus)) {
                continue;
            }
            if seen.insert(snippet.clone()) {
                sentences.push((snippet, words))
            }
            if sentences.len() == 128 {
                break 'scan;
            }
        }
    }
    let n = sentences.len();
    let mut edges = vec![Vec::new(); n];
    for (i, (_, a)) in sentences.iter().enumerate() {
        for (j, (_, b)) in sentences.iter().enumerate().skip(i + 1) {
            let overlap = a.intersection(b).count();
            if overlap > 0 {
                let w = overlap as f64 / ((a.len() * b.len()) as f64).sqrt();
                edges[i].push((j, w));
                edges[j].push((i, w));
            }
        }
    }
    let mut ranks: Vec<f64> = vec![1.; n];
    for _ in 0..12 {
        let mut next = vec![0.15; n];
        for (i, neighbors) in edges.iter().enumerate() {
            let total: f64 = neighbors.iter().map(|p| p.1).sum();
            for &(j, w) in neighbors {
                next[j] += 0.85 * ranks[i] * w / total;
            }
        }
        ranks = next;
    }
    let mut weights = BTreeMap::new();
    for (i, (_, words)) in sentences.iter().enumerate() {
        for word in words {
            *weights.entry(word).or_insert(0.) += ranks[i];
        }
    }
    let mut keywords: Vec<_> = weights.into_iter().collect();
    keywords.sort_by(|a, b| b.1.total_cmp(&a.1));
    let hits: Vec<_> = sentences
        .iter()
        .map(|(_, s)| s.intersection(&focus).count())
        .collect();
    let mut order: Vec<_> = (0..n)
        .filter(|&i| question.trim().is_empty() || hits[i] > 0)
        .collect();
    order.sort_by(|&i, &j| {
        hits[j]
            .cmp(&hits[i])
            .then_with(|| ranks[j].total_cmp(&ranks[i]))
    });
    order.truncate(3);
    order.sort_unstable();
    let summary = order
        .iter()
        .map(|&i| sentences[i].0.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (
        summary,
        keywords.into_iter().map(|(w, _)| w.clone()).collect(),
    )
}

fn classify(path: &Path, keywords: &[String]) -> &'static str {
    let mut words = terms(&path.file_stem().unwrap_or_default().to_string_lossy());
    words.extend(keywords.iter().take(24).cloned());
    let mut best = (0, "Documents");
    for (category, hints) in [
        (
            "Finance",
            "invoice receipt payment tax bank amount budget expenses billing subtotal",
        ),
        (
            "Legal",
            "agreement contract legal clause landlord tenant lease liability",
        ),
        (
            "Travel",
            "booking itinerary flight airline hotel boarding airport passport",
        ),
        (
            "Work",
            "meeting project agenda deadline milestones sprint deliverables",
        ),
        (
            "Education",
            "course lesson exam lecture semester assignment research thesis",
        ),
    ] {
        let score = hints
            .split_whitespace()
            .filter(|hint| words.iter().any(|w| w == hint))
            .count();
        if score > best.0 {
            best = (score, category)
        }
    }
    if best.0 > 0 {
        return best.1;
    }
    match path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tiff" | "heic" => "Photos",
        "mov" | "mp4" | "mkv" | "avi" | "webm" => "Video",
        "mp3" | "flac" | "wav" | "ogg" => "Audio",
        "zip" | "rar" | "7z" | "gz" => "Archives",
        "js" | "ts" | "rs" | "py" | "cpp" | "java" | "go" | "css" | "html" => "Code",
        "csv" | "xlsx" | "tsv" => "Spreadsheets",
        "txt" | "md" | "docx" | "pdf" => "Documents",
        _ => "Other",
    }
}
fn suggested_name(path: &Path, keywords: &[String]) -> Option<String> {
    let ext = path.extension()?.to_str()?;
    if !ext.chars().all(|c| c.is_ascii_alphanumeric()) || ext.len() > 12 {
        return None;
    }
    let title = keywords
        .iter()
        .filter(|w| w.len() <= 24 && w.chars().any(char::is_alphabetic))
        .take(4)
        .cloned()
        .collect::<Vec<_>>()
        .join("-");
    if title.is_empty() {
        return None;
    }
    let name = format!("{title}.{ext}");
    let target = filepika_core::operations::child(path.parent()?, &name).ok()?;
    if !target.try_exists().ok()? {
        return Some(name);
    }
    for i in 2..=99 {
        let name = format!("{title}-{i}.{ext}");
        if !path.with_file_name(&name).try_exists().ok()? {
            return Some(name);
        }
    }
    None
}

pub fn analyze(paths: Vec<PathBuf>, question: &str, control: &Control) -> Vec<Insight> {
    let mut extractor = Extractor::default();
    let mut results = Vec::new();
    for path in paths.into_iter().take(LIMIT) {
        if control.cancelled() {
            break;
        }
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && !is_link(&m))
        {
            continue;
        }
        let text = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            extractor.extract(&path, control)
        }))
        .ok()
        .flatten();
        let (mut summary, keywords) = excerpts(text.as_deref().unwrap_or_default(), question);
        let has_passage = !summary.is_empty();
        if summary.is_empty() {
            summary = if text.is_none() || keywords.is_empty() {
                "No readable text. Category based on filename and type."
            } else {
                "No matching passage found."
            }
            .into();
        }
        results.push(Insight {
            has_passage,
            category: classify(&path, &keywords),
            suggestion: suggested_name(&path, &keywords),
            path,
            summary,
        });
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translate_calendar_and_filters() {
        let day = "2026-01-05".parse::<Date>().unwrap();
        let query = |s| translate(s, day).unwrap();
        assert_eq!(
            query("Find PDFs in reports over 5 MB last week"),
            "path:reports size:>5mb after:2025-12-29 before:2026-01-05 ext:pdf"
        );
        assert_eq!(
            query("tagged Work last month"),
            "tag:work after:2025-12-01 before:2026-01-01"
        );
        assert_eq!(
            query("zip under 10KiB last 7 days"),
            "size:<10kib after:2025-12-30 before:2026-01-06 ext:zip"
        );
        assert_eq!(query("yesterday"), "after:2026-01-04 before:2026-01-05");
        assert!(translate("last 0 days", day).is_err());
        assert!(translate("after unknown", day).is_err());
        assert!(translate("show me files", day).is_err());
    }
    #[test]
    fn extracts_source_passages_and_keeps_files() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("scan.TXT");
        let source = "Invoice for the shipment. Payment deadline is Friday. The parcel ships on Monday. Please retain this invoice.";
        std::fs::write(&path, source).unwrap();
        let control = Control::default();
        let run = |q: &str| analyze(vec![path.clone()], q, &control).remove(0);
        let item = run("When is payment due?");
        assert_eq!(item.summary, "Payment deadline is Friday.");
        assert_eq!(item.category, "Finance");
        let first = item.suggestion.unwrap();
        assert!(first.ends_with(".TXT"));
        std::fs::write(tmp.path().join(&first), "keep").unwrap();
        let summary = run("");
        assert_ne!(summary.suggestion.unwrap(), first);
        assert_eq!(summary.summary.lines().count(), 3);
        assert!(summary.summary.lines().all(|line| source.contains(line)));
        assert_eq!(run("flight").summary, "No matching passage found.");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        control.cancel();
        assert!(analyze(vec![path], "", &control).is_empty());
    }
    #[test]
    fn finds_late_passages_in_long_documents() {
        let mut text = (0..160)
            .map(|i| format!("Section {i} ends here. "))
            .collect::<String>();
        text.push_str(&"word ".repeat(200));
        text.push_str("Payment deadline tomorrow.");
        assert!(excerpts(&text, "deadline").0.contains("Payment deadline"));
    }
    #[test]
    fn handles_binary_empty_and_unicode() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("video.mp4");
        std::fs::write(&path, [0, 1, 2]).unwrap();
        let item = analyze(vec![path], "", &Control::default()).remove(0);
        assert_eq!(item.category, "Video");
        assert!(item.suggestion.is_none());
        assert_eq!(
            excerpts("Été à Montréal. Café chaud.", "MONTRÉAL").0,
            "Été à Montréal."
        );
        assert_eq!(excerpts("", "").0, "");
    }
}
