//! Appearance > Shows through > My image: the person's picture behind the page.
//!
//! The page shrinks and blurs the picture itself and saves two copies here, in
//! the app's own folder, so the original can move or go. The window stays solid.

use base64::{engine::general_purpose::STANDARD, Engine};
use std::path::{Path, PathBuf};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

type CmdResult<T> = Result<T, String>;

const TYPES: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "webp", "avif", "tif", "tiff", "gif", "bmp"];
const MAX_PICTURE: u64 = 100_000_000;
/// The picture, and the same one blurred.
const FILES: [&str; 2] = ["picture.jpg", "blurred.jpg"];

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn folder(app: &tauri::AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_data_dir().map_err(err)?.join("background"))
}

fn read_picture(path: &Path) -> CmdResult<String> {
    if std::fs::metadata(path).map_err(err)?.len() > MAX_PICTURE {
        return Err("that picture is too large (over 100 MB)".into());
    }
    Ok(STANDARD.encode(std::fs::read(path).map_err(err)?))
}

fn save(dir: &Path, pictures: [&str; 2]) -> CmdResult<()> {
    let mut bytes = Vec::new();
    for p in pictures {
        let b = STANDARD.decode(p).map_err(err)?;
        if !b.starts_with(&[0xff, 0xd8]) {
            return Err("that isn't a picture".into());
        }
        bytes.push(b);
    }
    std::fs::create_dir_all(dir).map_err(err)?;
    // Both are written whole before either takes the old one's place.
    for (name, b) in FILES.iter().zip(&bytes) {
        std::fs::write(dir.join(format!("{name}.new")), b).map_err(err)?;
    }
    for name in FILES {
        std::fs::rename(dir.join(format!("{name}.new")), dir.join(name)).map_err(err)?;
    }
    Ok(())
}

fn load(dir: &Path) -> Option<[String; 2]> {
    let read = |name| std::fs::read(dir.join(name)).ok().map(|b| STANDARD.encode(b));
    Some([read(FILES[0])?, read(FILES[1])?])
}

/// Asks for a picture and returns it as base64, or nothing when cancelled.
#[tauri::command]
pub async fn pick_background(window: tauri::WebviewWindow) -> CmdResult<Option<String>> {
    let dialog = window.dialog().file().set_parent(&window).set_title("Choose a picture").add_filter("Pictures", TYPES);
    tokio::task::spawn_blocking(move || {
        let Some(file) = dialog.blocking_pick_file() else { return Ok(None) };
        read_picture(&file.into_path().map_err(err)?).map(Some)
    })
    .await
    .map_err(err)?
}

/// Keeps the picture and its blurred copy (JPEG, as base64) for the next start.
#[tauri::command]
pub async fn save_background(app: tauri::AppHandle, picture: String, blurred: String) -> CmdResult<()> {
    let dir = folder(&app)?;
    tokio::task::spawn_blocking(move || save(&dir, [&picture, &blurred])).await.map_err(err)?
}

/// The saved picture and its blurred copy, or nothing when there is none.
#[tauri::command]
pub async fn background(app: tauri::AppHandle) -> CmdResult<Option<[String; 2]>> {
    let dir = folder(&app)?;
    tokio::task::spawn_blocking(move || load(&dir)).await.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_both_copies_and_refuses_anything_else() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        assert!(load(&dir).is_none());
        let one = STANDARD.encode([0xff, 0xd8, 1]);
        let two = STANDARD.encode([0xff, 0xd8, 2]);
        save(&dir, [&one, &two]).unwrap();
        assert_eq!(load(&dir), Some([one.clone(), two.clone()]));
        // A bad one leaves the saved pair as it was.
        assert!(save(&dir, [&two, &STANDARD.encode("text")]).is_err());
        assert_eq!(load(&dir), Some([one, two]));
        std::fs::remove_file(dir.join(FILES[1])).unwrap();
        assert!(load(&dir).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
