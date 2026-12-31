#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;
use winit::event_loop::EventLoop;
use xdwlan_login_ui::app::{App, UserEvent};
use xdwlan_login_ui::utils::get_cache_folder;

fn lock_instance(path: &Path) -> io::Result<Option<File>> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => Err(err),
    }
}

#[cfg(target_os = "windows")]
fn main() -> anyhow::Result<()> {
    // Hold the OS lock for the tray's lifetime, before touching shared files.
    let Some(_instance) = lock_instance(&get_cache_folder().join("instance.lock"))? else {
        return Ok(());
    };

    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let mut app = App::new(&event_loop);

    App::register_events(&event_loop)?;
    event_loop.run_app(&mut app)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_is_rejected_and_a_stale_file_does_not_block_restart() {
        let path = std::env::temp_dir().join(format!("xdwlan-{}.lock", std::process::id()));
        let first = lock_instance(&path).unwrap().unwrap();
        assert!(lock_instance(&path).unwrap().is_none());
        drop(first);
        assert!(lock_instance(&path).unwrap().is_some());
        std::fs::remove_file(path).unwrap();
    }
}
