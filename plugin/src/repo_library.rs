//! Anonymous, read-only repository catalog and immutable prepared playback handles.
//! File/network work belongs to the library worker, never the audio callback.
use crate::demo::{Demo, Genre};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
};

const LIST: &str = "https://raw.githubusercontent.com/odfalik/felt-and-air/main/assets/demos/library.json";
const MAX: usize = 1024 * 1024;
const CAPACITY: usize = 128;
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Entry {
    pub name: String,
    pub sha: String,
    pub sha256: String,
    source_url: String,
    channels: Vec<u8>,
    pub credit_url: String,
    #[serde(default)] pub license: String,
    size: usize,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub description: String,
}
impl Entry {
    fn mask(&self) -> u16 {
        if self.channels.is_empty() { u16::MAX } else { self.channels.iter().fold(0, |mask, c| mask | (1 << c)) }
    }
    pub fn playback_key(&self) -> String {format!("{}:{:04x}",self.sha256,self.mask())}
    pub fn genre(&self) -> Genre {
        match self.genre.as_str() {
            "Jazz" => Genre::Jazz,
            "Classical" => Genre::Classical,
            _ => Genre::Other,
        }
    }
    /// The bundled repository snapshot can reuse the existing immutable demo object.
    /// The archive itself is neither rewritten nor added to the repository catalog.
    pub fn ready(&self, local: &[Demo], downloads: &Downloads) -> Option<usize> {
        if let Some(i)=known().iter().position(|e|e.sha256==self.sha256 && e.mask()==self.mask()) {
            if local.get(i).is_some_and(|d|d.built_in && d.title==self.title) {return Some(i);}
        }
        downloads.find(&self.playback_key()).map(|slot| local.len() + slot)
    }
}
fn parse_entries(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let mut rows: Vec<Entry> = serde_json::from_slice(bytes).map_err(|_| "Invalid library catalog")?;
    if rows.is_empty() || !rows.iter().all(|e| {
        !e.title.trim().is_empty() && e.kind == "file"
            && (1..=MAX).contains(&e.size)
            && e.name.len() <= 256
            && safe_name(&e.name)
            && e.sha256.len()==64 && e.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && e.channels.iter().all(|c| *c<16) && allowed_midi_url(e)
            && e.sha.len() == 40
            && e.sha.bytes().all(|b| b.is_ascii_hexdigit())
            && [".mid", ".midi"].iter().any(|suffix| e.name.to_ascii_lowercase().ends_with(suffix))
    }) { return Err("Invalid library entry".into()); }
    if rows.len() > CAPACITY {
        return Err("Library catalog exceeds the session limit".into());
    }
    // The manifest determines collection playback order; never sort by a filename.
    let mut seen = BTreeSet::new();
    if !rows.iter().all(|e|seen.insert(e.sha.clone())) { return Err("Duplicate library entry".into()); }
    for row in &mut rows {
        if row.title.is_empty() {
            row.title = row
                .name
                .rsplit_once('.')
                .map_or(row.name.as_str(), |x| x.0)
                .trim_start_matches(|c: char| c.is_ascii_digit() || c == '-')
                .replace(['-', '_'], " ");
        }
        truncate(&mut row.title, 256);
        truncate(&mut row.artist, 256);
        truncate(&mut row.description, 1024);
    }
    Ok(rows)
}
fn truncate(value: &mut String, limit: usize) {
    let mut end = value.len().min(limit);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value.truncate(end);
}
fn known() -> &'static [Entry] {
    static KNOWN: OnceLock<Vec<Entry>> = OnceLock::new();
    KNOWN.get_or_init(|| {
        parse_entries(include_bytes!("../../assets/demos/library.json")).expect("valid repository library metadata")
    })
}
pub(crate) fn known_catalog() -> Vec<Entry> {
    known().to_vec()
}
const RAW: &str = "https://raw.githubusercontent.com/odfalik/felt-and-air/main/assets/demos/";
fn safe_name(name: &str) -> bool {
    let leaf=name.strip_prefix("jazz/").or_else(||name.strip_prefix("maestro/")).unwrap_or(name);
    !leaf.starts_with('.') && leaf.bytes().all(|b|b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
fn allowed_midi_url(e:&Entry)->bool { safe_name(&e.name) && e.source_url.strip_prefix(RAW)==Some(e.name.as_str()) }
fn fetch(url: &str, accept: &str) -> Result<Vec<u8>, String> {
    let out = Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "-q",
            "--globoff", "--silent",
            "--show-error",
            "--fail",
            "--proto",
            "=https",
            "--connect-timeout",
            "5",
            "--max-time",
            "20",
            "--max-filesize",
            "1048576",
            "--header",
            accept,
            "--",
            url,
        ])
        .output()
        .map_err(|_| "Could not start the library downloader")?;
    if !out.status.success() || out.stdout.len() > MAX {
        return Err("Library connection unavailable".into());
    }
    Ok(out.stdout)
}
fn cache_dir() -> Result<PathBuf, String> {
    crate::paths::support_dir().map(|p| p.join("github-midi")).ok_or_else(|| "No application support folder".into())
}
fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > MAX as u64 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Library file exceeds limit"));
    }
    let mut bytes = Vec::new();
    file.take(MAX as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Library file exceeds limit"));
    }
    Ok(bytes)
}
fn save(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if data.len() > MAX {
        return Err("Library cache exceeds limit".into());
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| e.to_string())?;
    let result = file.write_all(data).and_then(|_| {
        file.sync_all()?;
        fs::rename(&tmp, path)
    });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|e| e.to_string())
}
pub(crate) fn catalog(refresh: bool) -> Result<Vec<Entry>, String> {
    catalog_at(&cache_dir()?, refresh)
}
fn catalog_at(dir: &Path, refresh: bool) -> Result<Vec<Entry>, String> {
    let path = dir.join("library.json");
    let cached = read(&path).ok().and_then(|b| parse_entries(&b).ok());
    if refresh {
        if let Ok(bytes) = fetch(LIST, "Accept: application/json") {
            if let Ok(rows) = parse_entries(&bytes) {
                save(&path, &bytes)?;
                return Ok(rows);
            }
        }
    }
    Ok(cached.unwrap_or_else(known_catalog))
}
fn bundled_bytes(entry: &Entry) -> Option<&'static [u8]> {
    let known = known();
    if !known.iter().any(|e| e.name == entry.name && e.sha256 == entry.sha256 && e.size == entry.size) {
        return None;
    }
    macro_rules! assets { ($($name:literal),+) => {match entry.name.as_str() { $( $name => Some(&include_bytes!(concat!("../../assets/demos/",$name))[..]), )+ _=>None }} }
    assets!("01-midnight-felt-ballad.mid",
        "02-st-james-infirmary.mid",
        "03-after-youve-gone-swing.mid",
        "04-satie-gymnopedie-1.mid",
        "05-bach-bwv846-prelude.mid",
        "jazz/jazz-stella-solo.mid",
        "jazz/jazz-my-funny-valentine.mid",
        "jazz/jazz-autumn-in-ny.mid",
        "jazz/jazz-green-dolphin.mid",
        "jazz/jazz-someday-my-prince.mid",
        "jazz/jazz-waterfront.mid",
        "jazz/jazz-blue-bossa-piano.mid",
        "jazz/jazz-desafinado-piano.mid",
        "jazz/jazz-zingaro-piano.mid",
        "jazz/jazz-hymn-to-freedom-piano.mid",
        "maestro/01.mid",
        "maestro/02.mid",
        "maestro/03.mid",
        "maestro/04.mid",
        "maestro/05.mid",
        "maestro/06.mid",
        "maestro/07.mid",
        "maestro/08.mid",
        "maestro/09.mid",
        "maestro/10.mid",
        "maestro/11.mid")
}
pub(crate) fn bundled_demos() -> Vec<Demo> {
    known().iter().map(|e| {
        let bytes=bundled_bytes(e).expect("catalog asset missing");
        let mut demo=decode(e,bytes).expect("invalid bundled MIDI");
        demo.built_in=true;
        demo
    }).collect()
}
fn decode(entry: &Entry, bytes: &[u8]) -> Result<Demo, String> {
    use piano_engine::GrandOptions;
    use sha2::{Digest,Sha256};
    if bytes.len() != entry.size || !bytes.starts_with(b"MThd") || format!("{:x}",Sha256::digest(bytes)) != entry.sha256 {
        return Err("Incomplete or invalid MIDI file".into());
    }
    let (events, score) = crate::demo::decode_score_channels(bytes, GrandOptions::default().let_off_mm * 1e-3,entry.mask())
        .ok_or("No playable MIDI events")?;
    Ok(Demo {
        score,
        title: entry.title.clone(),
        note: entry.description.clone(),
        genre: entry.genre(),
        built_in: false,
        seconds: events.last().unwrap().seconds,
        events,
    })
}
pub(crate) fn download(entry: &Entry) -> Result<Demo, String> {
    if let Some(bytes) = bundled_bytes(entry) {
        return decode(entry, bytes);
    }
    download_at(&cache_dir()?, entry)
}
fn download_at(dir: &Path, entry: &Entry) -> Result<Demo, String> {
    let path = dir.join(format!("{}.mid", entry.sha256));
    if let Ok(bytes) = read(&path) {
        if let Ok(demo) = decode(entry, &bytes) {
            return Ok(demo);
        }
    }
    if let Some(bytes) = bundled_bytes(entry) {
        return decode(entry, bytes);
    }
    if !allowed_midi_url(entry) {return Err("Invalid library source".into());}
    let bytes = fetch(&entry.source_url, "Accept: audio/midi")?;
    let demo = decode(entry, &bytes)?;
    save(&path, &bytes)?;
    Ok(demo)
}
/// Published once and retained by Shared. Audio readers never lock or release ownership.
pub(crate) struct Downloads {
    slots: Vec<OnceLock<(String, Demo)>>,
}
impl Downloads {
    pub fn new() -> Self {
        Self { slots: (0..CAPACITY).map(|_| OnceLock::new()).collect() }
    }
    pub fn find(&self, sha: &str) -> Option<usize> {
        self.slots.iter().position(|s| s.get().is_some_and(|(key, _)| key == sha))
    }
    pub fn add(&self, sha: String, demo: Demo) -> Result<usize, String> {
        if let Some(i) = self.find(&sha) {
            return Ok(i);
        }
        let i = self.slots.iter().position(|s| s.get().is_none()).ok_or("Session library is full")?;
        self.slots[i].set((sha, demo)).map_err(|_| "Could not prepare this piece")?;
        Ok(i)
    }
    pub fn get(&self, i: usize) -> Option<&Demo> {
        Some(&self.slots.get(i)?.get()?.1)
    }
}
pub(crate) struct Collection {
    pub name: String,
    pub tracks: Box<[usize]>,
}
pub(crate) struct Collections {
    slots: Vec<OnceLock<Collection>>,
}
impl Collections {
    pub fn new() -> Self {
        Self { slots: (0..CAPACITY).map(|_| OnceLock::new()).collect() }
    }
    pub fn add(&self, name: String, tracks: Vec<usize>) -> Result<usize, String> {
        if tracks.is_empty() || tracks.len() > CAPACITY {
            return Err("Invalid prepared collection".into());
        }
        if let Some(i) = self
            .slots
            .iter()
            .position(|s| s.get().is_some_and(|c| c.name == name && c.tracks.as_ref() == tracks.as_slice()))
        {
            return Ok(i);
        }
        let i = self.slots.iter().position(|s| s.get().is_none()).ok_or("Session collection limit reached")?;
        self.slots[i]
            .set(Collection { name, tracks: tracks.into_boxed_slice() })
            .map_err(|_| "Could not prepare collection")?;
        Ok(i)
    }
    pub fn get(&self, i: usize) -> Option<&Collection> {
        self.slots.get(i)?.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{shared::Input, tests::TempDir, PhysicalPiano};
    #[test]
    fn offline_repository_catalog_and_scores_are_complete() {
        let tmp = TempDir::new();
        let rows = catalog_at(&tmp.0, false).unwrap();
        assert_eq!(rows.len(), 26);
        assert_eq!(rows.iter().filter(|e|e.channels==[0]).count(),10);
        assert_eq!(rows.iter().filter(|e|e.name.starts_with("maestro/") && e.license=="CC-BY-NC-SA-4.0").count(),11);
        for entry in &rows {
            assert!(bundled_bytes(entry).is_some());
            let demo = download_at(&tmp.0, entry).unwrap();
            assert!(!demo.events.is_empty() && demo.seconds > 0.0 && !entry.title.is_empty());
            assert!(demo.score.keys.iter().any(|lane| !lane.is_empty()));
            assert!(demo.score.keys.iter().all(|lane| lane.windows(2).all(|n| n[0].on <= n[1].on)));
        }
        assert!(!tmp.0.join("library.json").exists(), "offline snapshot needs no network or cache creation");
    }
    #[test]
    fn trio_filter_removes_accompaniment_without_changing_the_source_bytes() {
        let entry=known_catalog().into_iter().find(|e|e.name=="jazz/jazz-blue-bossa-piano.mid").unwrap();
        let bytes=bundled_bytes(&entry).unwrap();
        assert_eq!(entry.mask(),1);
        let piano=decode(&entry,bytes).unwrap();
        let mut all=entry.clone(); all.channels.clear();
        let unfiltered=decode(&all,bytes).unwrap();
        assert!(piano.events.len()<unfiltered.events.len());
        let expected=crate::demo::decode_score_channels(bytes,piano_engine::GrandOptions::default().let_off_mm*1e-3,1).unwrap().0;
        assert_eq!(piano.events.len(),expected.len());
        for (a,b) in piano.events.iter().zip(expected) {assert_eq!((a.seconds,a.kind,a.a,a.b),(b.seconds,b.kind,b.a,b.b));}
        let mut bad=bytes.to_vec();bad[20]^=1;assert!(decode(&entry,&bad).is_err());
        let mut bad=entry.clone();bad.source_url="https://example.com/bad.mid".into();assert!(!allowed_midi_url(&bad));
    }
    #[test]
    fn cached_public_piece_plays_through_the_demo_transport() {
        let tmp = TempDir::new();
        let mut entry = known_catalog().remove(4);
        entry.title = "Catalog-authored title".into();
        save(&tmp.0.join("library.json"), &serde_json::to_vec(&vec![entry.clone()]).unwrap()).unwrap();
        save(&tmp.0.join(format!("{}.mid", entry.sha256)), bundled_bytes(&entry).unwrap()).unwrap();
        let entry = catalog_at(&tmp.0, false).unwrap().remove(0);
        assert_eq!(entry.title,"Catalog-authored title");
        let demo = download_at(&tmp.0, &entry).unwrap();
        let mut piano = PhysicalPiano::with_demos(|| Default::default());
        assert!(piano.initialize_engine(48000.0, 512));
        let slot = piano.shared.downloads.add(entry.sha, demo).unwrap();
        piano.input(Input::PlayDemo(slot));
        for _ in 0..70 {
            piano.render_segments(512, || None);
        }
        assert!(piano.player.next > 0 && piano.left.iter().any(|x| x.abs() > 0.0));
    }
}
