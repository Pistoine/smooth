//! What was copied, written so that only this user of this computer can read it. Windows keeps the key.
//!
//! Other programs cannot read such a picture. When one is dragged out, opened or drawn on they get a copy
//! in a folder of its own, which is taken back later, with whatever was drawn on it.
use crate::util::data_dir;
use smooth_core::store::write_atomic;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::*;

/// What a sealed file begins with.
const MARK: &[u8] = b"smooth sealed 1\n";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
/// How long another program may need a copy it was given. Some read a file only when they send it.
const LENT: Duration = Duration::from_secs(24 * 3600);

/// Copies are handed out and taken back by several threads.
static LENDING: Mutex<()> = Mutex::new(());

pub fn seal(b: &[u8]) -> Result<Vec<u8>> {
    let mut out = MARK.to_vec();
    out.extend(crypt(b, true)?);
    Ok(out)
}
/// Files of older versions are not sealed, and come back as they are. `InvalidData` when it is sealed and Windows does not
/// open it, for example because it came from another computer.
pub fn unseal(b: Vec<u8>) -> Result<Vec<u8>> {
    match b.strip_prefix(MARK) {
        Some(b) => crypt(b, false),
        None => Ok(b),
    }
}
fn crypt(b: &[u8], lock: bool) -> Result<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB { cbData: b.len().try_into().map_err(|_| Error::from(ErrorKind::InvalidInput))?, pbData: b.as_ptr() as _ };
    let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        // Never a window with a question: nobody would know what it is about.
        if lock {
            CryptProtectData(&from, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to)
        } else {
            CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to)
        }
        .map_err(|e| Error::new(ErrorKind::InvalidData, e.message()))?;
        let out = if to.cbData == 0 { vec![] } else { std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec() };
        let _ = LocalFree(Some(HLOCAL(to.pbData as _)));
        Ok(out)
    }
}

pub fn save(path: &Path, b: &[u8]) -> Result<()> {
    write_atomic(path, &seal(b)?)
}
pub fn read(path: &Path) -> Result<Vec<u8>> {
    unseal(std::fs::read(path)?)
}

/// The pictures that were copied.
pub struct Pictures {
    kept: PathBuf,
    lent: PathBuf,
}
pub fn pictures() -> Pictures {
    Pictures::of(&data_dir())
}
impl Pictures {
    fn of(data: &Path) -> Pictures {
        Pictures { kept: data.join("stash"), lent: data.join("out") }
    }
    /// Is it one of them, and not a file of the user's?
    pub fn holds(&self, path: &str) -> bool {
        Path::new(path).starts_with(&self.kept)
    }
    fn copy_of(&self, path: &Path) -> Option<PathBuf> {
        Some(self.lent.join(path.strip_prefix(&self.kept).ok()?))
    }
    /// As it is now: somebody may be drawing on the copy.
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let path = Path::new(path);
        let drawn = self.copy_of(path).and_then(|c| std::fs::read(c).ok()).filter(|b| b.starts_with(PNG));
        drawn.map_or_else(|| read(path), Ok)
    }
    /// A file other programs can read. One that is none of ours is that file already.
    pub fn lend(&self, path: &str) -> Result<String> {
        self.tidy();
        let Some(copy) = self.copy_of(Path::new(path)) else { return Ok(path.into()) };
        let _one = LENDING.lock().unwrap();
        if !copy.exists() {
            write_atomic(&copy, &read(Path::new(path))?)?;
        }
        Ok(copy.to_string_lossy().into_owned())
    }
    /// Does anybody have a copy?
    pub fn lending(&self) -> bool {
        self.lent.exists()
    }
    /// Remove the copies nobody can still be waiting for.
    pub fn tidy(&self) {
        self.take_back(LENT);
    }
    /// Remove the copies nobody has touched for that long, and keep what was drawn on them.
    pub fn take_back(&self, age: Duration) {
        let _one = LENDING.lock().unwrap();
        for copy in files(&self.lent) {
            let old = copy.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() >= age);
            let Ok(name) = copy.strip_prefix(&self.lent) else { continue };
            let kept = self.kept.join(name);
            // Somebody may have saved a file of their own there. That one is not ours to delete.
            if !old || !kept.exists() {
                continue;
            }
            // Busy: the next time will do.
            let Ok(now) = std::fs::read(&copy) else { continue };
            let changed = now.starts_with(PNG) && read(&kept).ok().as_ref() != Some(&now);
            if changed && save(&kept, &now).is_err() {
                continue;
            }
            remove(&copy, &self.lent);
        }
        let _ = std::fs::remove_dir(&self.lent);
    }
    pub fn delete(&self, path: &str) {
        let _one = LENDING.lock().unwrap();
        let path = Path::new(path);
        if let Some(copy) = self.copy_of(path) {
            remove(&copy, &self.lent);
            remove(path, &self.kept);
        }
    }
    /// Older versions wrote pictures down as they were.
    pub fn seal_all(&self) {
        for f in files(&self.kept) {
            // One at a time, so that one deleted meanwhile does not come back.
            let _one = LENDING.lock().unwrap();
            let plain = std::fs::read(&f).ok().filter(|b| b.starts_with(PNG));
            if let Some(b) = plain {
                let _ = save(&f, &b);
            }
        }
    }
}
/// The pictures in a folder and in the folders in it. There are no deeper ones.
fn files(dir: &Path) -> Vec<PathBuf> {
    let list = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let all = list(dir).into_iter().flat_map(|p| if p.is_dir() { list(&p) } else { vec![p] });
    all.filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "png")).collect()
}
/// Its folder goes with it; one that is not empty stays by itself.
fn remove(file: &Path, root: &Path) {
    let _ = std::fs::remove_file(file);
    if let Some(dir) = file.parent().filter(|d| *d != root) {
        let _ = std::fs::remove_dir(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Folder {
            let d = std::env::temp_dir().join(format!("smooth-vault-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Folder(d)
        }
        fn pictures(&self) -> Pictures {
            Pictures::of(&self.0)
        }
        fn picture(&self, name: &str) -> String {
            self.0.join("stash").join(name).to_string_lossy().into_owned()
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn png(what: &str) -> Vec<u8> {
        [PNG, what.as_bytes()].concat()
    }
    fn on_disk(path: &str) -> Vec<u8> {
        std::fs::read(path).unwrap()
    }

    #[test]
    fn nothing_readable_is_on_the_disk() {
        let d = Folder::new("seal");
        let p = d.0.join("list.dat");
        for text in ["", "a password in a list"] {
            save(&p, text.as_bytes()).unwrap();
            let raw = std::fs::read(&p).unwrap();
            assert!(raw.starts_with(MARK) && (text.is_empty() || !raw.windows(text.len()).any(|w| w == text.as_bytes())));
            assert_eq!(read(&p).unwrap(), text.as_bytes());
        }
        assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 1, "nothing is left beside it");
    }
    #[test]
    fn damage_is_noticed() {
        let d = Folder::new("damage");
        let p = d.0.join("list.dat");
        save(&p, b"something").unwrap();
        let mut raw = std::fs::read(&p).unwrap();
        *raw.last_mut().unwrap() ^= 1;
        std::fs::write(&p, raw).unwrap();
        assert_eq!(read(&p).unwrap_err().kind(), ErrorKind::InvalidData);
    }
    #[test]
    fn old_pictures_are_sealed_and_still_open() {
        let d = Folder::new("old");
        let (new, old) = (d.picture(r"0a\Screenshot.png"), d.picture("0b.png"));
        for p in [&new, &old] {
            write_atomic(Path::new(p), &png("x")).unwrap();
        }
        d.pictures().seal_all();
        d.pictures().seal_all();
        for p in [&new, &old] {
            assert!(on_disk(p).starts_with(MARK));
            assert_eq!(d.pictures().read(p).unwrap(), png("x"), "sealed once, not twice");
        }
    }
    #[test]
    fn a_copy_comes_back_with_what_was_drawn_on_it() {
        let d = Folder::new("lend");
        let (v, p) = (d.pictures(), d.picture(r"0a\Screenshot.png"));
        save(Path::new(&p), &png("before")).unwrap();
        let copy = v.lend(&p).unwrap();
        assert_eq!(on_disk(&copy), png("before"));
        assert!(copy.ends_with("Screenshot.png") && v.lending());
        std::fs::write(&copy, png("after")).unwrap();
        assert_eq!(v.read(&p).unwrap(), png("after"), "at once");
        assert_eq!(v.lend(&p).unwrap(), copy);
        assert_eq!(on_disk(&copy), png("after"), "lending it again does not undo the drawing");
        v.take_back(LENT);
        assert!(Path::new(&copy).exists(), "still in use");
        v.take_back(Duration::ZERO);
        assert!(!d.0.join("out").exists() && !v.lending());
        assert!(on_disk(&p).starts_with(MARK));
        assert_eq!(v.read(&p).unwrap(), png("after"));
    }
    #[test]
    fn a_copy_is_gone_after_a_day() {
        let d = Folder::new("day");
        let (v, p) = (d.pictures(), d.picture(r"0a\Screenshot.png"));
        save(Path::new(&p), &png("x")).unwrap();
        let copy = v.lend(&p).unwrap();
        v.tidy();
        assert!(Path::new(&copy).exists());
        let then = std::time::SystemTime::now() - LENT - Duration::from_secs(60);
        std::fs::File::options().write(true).open(&copy).unwrap().set_modified(then).unwrap();
        v.tidy();
        assert!(!Path::new(&copy).exists());
        assert_eq!(v.read(&p).unwrap(), png("x"));
    }
    #[test]
    fn a_file_somebody_saved_there_stays() {
        let d = Folder::new("foreign");
        let (v, p) = (d.pictures(), d.picture(r"0a\Screenshot.png"));
        save(Path::new(&p), &png("x")).unwrap();
        let own = Path::new(&v.lend(&p).unwrap()).with_file_name("mine.png");
        std::fs::write(&own, png("mine")).unwrap();
        v.take_back(Duration::ZERO);
        v.delete(&p);
        assert_eq!(std::fs::read(own).unwrap(), png("mine"));
        assert!(!Path::new(&p).exists());
    }
    #[test]
    fn deleting_takes_the_copy_along() {
        let d = Folder::new("delete");
        let (v, p) = (d.pictures(), d.picture(r"0a\Screenshot.png"));
        save(Path::new(&p), &png("x")).unwrap();
        let copy = v.lend(&p).unwrap();
        v.delete(&p);
        assert!(!Path::new(&copy).exists() && !Path::new(&p).parent().unwrap().exists());
    }
    #[test]
    fn files_of_the_user_are_left_alone() {
        let d = Folder::new("theirs");
        let own = d.0.join("holiday.png");
        std::fs::write(&own, png("x")).unwrap();
        let own = own.to_string_lossy().into_owned();
        let v = d.pictures();
        assert!(!v.holds(&own) && v.holds(&d.picture("0b.png")));
        assert_eq!(v.lend(&own).unwrap(), own);
        v.delete(&own);
        assert_eq!(on_disk(&own), png("x"));
    }
}
