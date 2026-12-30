#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use dogear_core::{
    add::{self, Candidate},
    collections::{self, Collections},
    device::Kobo,
    edit::PreparedEdit,
    epub::{self, Metadata},
    library::{self, LibraryBook},
    mirror::{self, Report},
    settings::{self, Settings},
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};
use tauri::{ipc::Response, Manager, State};

/// Serializes every device access. Also held while the app closes, so a write
/// is never cut short.
struct App {
    device: Mutex<()>,
    data: PathBuf,
}

impl App {
    fn backups(&self) -> PathBuf {
        self.data.join("backups")
    }

    fn settings_file(&self) -> PathBuf {
        self.data.join("settings.json")
    }

    fn copy_folder(&self) -> Result<Option<PathBuf>> {
        Ok(settings::load(&self.settings_file())?.copy_folder)
    }

    fn set_copy_folder(&self, copy_folder: Option<PathBuf>) -> Result<()> {
        settings::save(&self.settings_file(), &Settings { copy_folder })
    }
}

#[derive(Serialize)]
struct Library {
    firmware: String,
    free: u64,
    total: u64,
    books: Vec<LibraryBook>,
    collections: Collections,
    copy_folder: Option<PathBuf>,
}

#[derive(Serialize)]
struct Inspection {
    name: String,
    candidate: Option<Candidate>,
    error: Option<String>,
}

fn connected() -> Option<Kobo> {
    // A plain folder can stand in for the device during development.
    match std::env::var_os("DOGEAR_DEVICE") {
        Some(root) => Kobo::open(Path::new(&root)).ok(),
        None => Kobo::detect(),
    }
}

async fn with_kobo<T: Send + 'static>(
    app: State<'_, Arc<App>>,
    action: impl FnOnce(&App, Kobo) -> Result<T> + Send + 'static,
) -> Result<T, String> {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = app.device.lock().unwrap_or_else(PoisonError::into_inner);
        connected()
            .context("No Kobo connected")
            .and_then(|kobo| action(&app, kobo))
            .map_err(|error| format!("{error:#}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn is_connected() -> bool {
    connected().is_some()
}

#[tauri::command]
async fn load_library(app: State<'_, Arc<App>>) -> Result<Library, String> {
    with_kobo(app, |app, kobo| {
        Ok(Library {
            free: fs2::available_space(&kobo.root)?,
            total: fs2::total_space(&kobo.root)?,
            books: library::books(&kobo)?,
            collections: collections::list(&kobo)?,
            copy_folder: app.copy_folder()?,
            firmware: kobo.firmware,
        })
    })
    .await
}

/// Raw image bytes, empty when the book has no cover.
#[tauri::command]
async fn cover(app: State<'_, Arc<App>>, path: PathBuf) -> Result<Response, String> {
    with_kobo(app, move |_, kobo| {
        let image = epub::read_cover(&kobo.book_path(&path)?)?;
        Ok(Response::new(image.unwrap_or_default()))
    })
    .await
}

#[tauri::command]
async fn save_metadata(
    app: State<'_, Arc<App>>,
    path: PathBuf,
    metadata: Metadata,
) -> Result<(), String> {
    with_kobo(app, move |app, kobo| {
        PreparedEdit::new(&kobo, &path, &metadata)?.apply(&app.backups())?;
        Ok(())
    })
    .await
}

#[tauri::command]
async fn pick_books(title: String) -> Vec<PathBuf> {
    let files = rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter("EPUB", &["epub"])
        .pick_files()
        .await;
    files
        .unwrap_or_default()
        .iter()
        .map(|file| file.path().to_owned())
        .collect()
}

#[tauri::command]
async fn inspect_books(
    app: State<'_, Arc<App>>,
    sources: Vec<PathBuf>,
) -> Result<Vec<Inspection>, String> {
    with_kobo(app, move |_, kobo| {
        Ok(sources
            .iter()
            .map(|source| {
                let result = add::inspect(&kobo, source);
                Inspection {
                    name: source
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    error: result.as_ref().err().map(|error| format!("{error:#}")),
                    candidate: result.ok(),
                }
            })
            .collect())
    })
    .await
}

#[tauri::command]
async fn add_book(
    app: State<'_, Arc<App>>,
    source: PathBuf,
    metadata: Metadata,
) -> Result<(), String> {
    with_kobo(app, move |app, kobo| {
        add::add(&kobo, &source, &metadata, app.copy_folder()?.as_deref())?;
        Ok(())
    })
    .await
}

/// Returns None when the user cancels.
#[tauri::command]
async fn pick_copy_folder(
    app: State<'_, Arc<App>>,
    title: String,
) -> Result<Option<PathBuf>, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_title(title)
        .pick_folder()
        .await;
    let Some(folder) = picked else {
        return Ok(None);
    };
    with_kobo(app, move |app, kobo| {
        let folder = mirror::validate(&kobo, folder.path())?;
        app.set_copy_folder(Some(folder.clone()))?;
        Ok(Some(folder))
    })
    .await
}

/// Files already copied stay where they are.
#[tauri::command]
async fn stop_copies(app: State<'_, Arc<App>>) -> Result<(), String> {
    with_kobo(app, |app, _| app.set_copy_folder(None)).await
}

#[tauri::command]
async fn copy_books(app: State<'_, Arc<App>>) -> Result<Option<Report>, String> {
    with_kobo(app, |app, kobo| {
        app.copy_folder()?
            .map(|folder| mirror::sync(&kobo, &folder, &app.backups()))
            .transpose()
    })
    .await
}

#[tauri::command]
async fn save_collection(
    app: State<'_, Arc<App>>,
    current: Option<String>,
    name: String,
    books: Vec<PathBuf>,
) -> Result<(), String> {
    with_kobo(app, move |app, kobo| {
        collections::save(&kobo, current.as_deref(), &name, &books, &app.backups())
    })
    .await
}

#[tauri::command]
async fn delete_collection(app: State<'_, Arc<App>>, name: String) -> Result<(), String> {
    with_kobo(app, move |app, kobo| {
        collections::delete(&kobo, &name, &app.backups())
    })
    .await
}

#[tauri::command]
async fn eject(app: State<'_, Arc<App>>) -> Result<(), String> {
    with_kobo(app, |_, kobo| kobo.eject()).await
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let data = match std::env::var_os("DOGEAR_DATA") {
                Some(folder) => PathBuf::from(folder),
                None => app.path().data_dir()?.join("Dogear"),
            };
            app.manage(Arc::new(App {
                device: Mutex::new(()),
                data,
            }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            is_connected,
            load_library,
            cover,
            save_metadata,
            pick_books,
            inspect_books,
            add_book,
            pick_copy_folder,
            stop_copies,
            copy_books,
            save_collection,
            delete_collection,
            eject
        ])
        .build(tauri::generate_context!())
        .expect("Cannot start Dogear")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                let app = app.state::<Arc<App>>();
                drop(app.device.lock());
            }
        });
}
