use super::*;
use lopdf::{Document, Object, dictionary};

fn load(path: &Path) -> io::Result<Document> {
    if path.metadata()?.len() > 256 * 1024 * 1024 {
        return Err(io::Error::other("PDF exceeds 256 MiB."));
    }
    let doc = Document::load(path).map_err(io::Error::other)?;
    if doc.is_encrypted() || doc.get_pages().is_empty() {
        return Err(io::Error::other(
            "Choose an unlocked PDF with at least one page.",
        ));
    }
    Ok(doc)
}
fn save(mut doc: Document, out: &Path) -> io::Result<()> {
    doc.prune_objects();
    doc.compress();
    doc.save_to(&mut fs::File::create_new(out)?)
        .map_err(io::Error::other)
}
fn merge(files: &[PathBuf], out: &Path, job: &Job) -> io::Result<()> {
    if files.len() < 2 {
        return Err(io::Error::other("Select at least two PDFs."));
    }
    let mut merged = Document::with_version("1.7");
    let parent = merged.new_object_id();
    let mut children = vec![];
    let mut count = 0;
    // Keep each input's page subtree intact, including inherited resources and geometry.
    for (i, file) in files.iter().enumerate() {
        job.check()?;
        let mut doc = load(file)?;
        doc.renumber_objects_with(merged.max_id + 1);
        let root = doc
            .catalog()
            .and_then(|c| c.get(b"Pages"))
            .and_then(Object::as_reference)
            .map_err(io::Error::other)?;
        count += doc.get_pages().len();
        doc.get_dictionary_mut(root)
            .map_err(io::Error::other)?
            .set("Parent", parent);
        children.push(Object::Reference(root));
        merged.max_id = doc.max_id;
        merged.objects.append(&mut doc.objects);
        job.progress((i + 1) as f32 / files.len() as f32);
    }
    merged.objects.insert(
        parent,
        Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>count as i64,"Kids"=>children}),
    );
    let catalog = merged.add_object(dictionary! {"Type"=>"Catalog","Pages"=>parent});
    merged.trailer.set("Root", catalog);
    save(merged, out)
}
pub(super) fn convert(
    path: &Path,
    files: &[PathBuf],
    out: &Path,
    fmt: Format,
    job: &Job,
) -> io::Result<()> {
    match fmt {
        Merge => merge(files, out, job),
        Compress => {
            save(load(path)?, out)?;
            if out.metadata()?.len() >= path.metadata()?.len() {
                return Err(io::Error::other(
                    "Already optimized. No smaller copy produced.",
                ));
            }
            Ok(())
        }
        Split => {
            let doc = load(path)?;
            let pages = doc.get_pages();
            fs::create_dir(out)?;
            let root = doc
                .catalog()
                .and_then(|c| c.get(b"Pages"))
                .and_then(Object::as_reference)
                .map_err(io::Error::other)?;
            for (&number, &page) in &pages {
                job.check()?;
                let mut copy = doc.clone();
                // Retain the path to this leaf so inherited resources and page boxes survive.
                let mut child = page;
                let mut seen = std::collections::HashSet::new();
                while child != root {
                    if !seen.insert(child) {
                        return Err(io::Error::other("Circular PDF page tree."));
                    }
                    let parent = copy
                        .get_dictionary(child)
                        .and_then(|d| d.get(b"Parent"))
                        .and_then(Object::as_reference)
                        .map_err(io::Error::other)?;
                    let node = copy.get_dictionary_mut(parent).map_err(io::Error::other)?;
                    node.set("Kids", vec![Object::Reference(child)]);
                    node.set("Count", 1);
                    child = parent;
                }
                let catalog = copy.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
                copy.trailer.set("Root", catalog);
                save(copy, &out.join(format!("Page {number:04}.pdf")))?;
                job.progress(number as f32 / pages.len() as f32);
            }
            Ok(())
        }
        _ => unreachable!(),
    }
}
