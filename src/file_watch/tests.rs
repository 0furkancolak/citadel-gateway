use super::*;

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("citadel-watch-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_change_is_reported_once_and_only_after_it_settled() {
    let directory = Directory::new("settled");
    let file = directory.0.join("file");
    fs::write(&file, "one").unwrap();
    let mut watch = FileWatch::new(vec![file.clone()]);
    assert!(!watch.has_settled_change());
    fs::write(&file, "three").unwrap();
    assert!(!watch.has_settled_change(), "the writer may not be done");
    assert!(watch.has_settled_change());
    assert!(!watch.has_settled_change(), "one change is reported once");
}

#[test]
fn a_replaced_file_and_a_missing_one_count_as_changes() {
    let directory = Directory::new("replaced");
    let (file, other) = (directory.0.join("file"), directory.0.join("other"));
    fs::write(&file, "same").unwrap();
    let mut watch = FileWatch::new(vec![file.clone()]);
    fs::write(&other, "same").unwrap();
    fs::rename(&other, &file).unwrap();
    assert_eq!([watch.has_settled_change(), watch.has_settled_change()], [false, true]);
    fs::remove_file(&file).unwrap();
    assert_eq!([watch.has_settled_change(), watch.has_settled_change()], [false, true]);
}
