//! `IFileOpenDialog` and `IFileSaveDialog`. Runs on a worker thread.

use super::ffi::*;
use crate::backend::DialogKind;
use crate::{FileDialog, ParentWindow};
use std::path::PathBuf;
use std::ptr::null_mut;

fn check(hr: HRESULT, what: &str) -> Result<(), String> {
    if hr < 0 { Err(format!("{what} failed (0x{:08X})", hr as u32)) } else { Ok(()) }
}

/// Shows the dialog and waits for it. Cancel gives no paths.
pub(super) fn show(kind: DialogKind, d: &FileDialog) -> Result<Vec<PathBuf>, String> {
    let _com = Apartment::enter();
    let (clsid, iid) = match kind {
        DialogKind::Save => (CLSID_FILE_SAVE_DIALOG, IID_IFILE_SAVE_DIALOG),
        _ => (CLSID_FILE_OPEN_DIALOG, IID_IFILE_OPEN_DIALOG),
    };
    let mut obj = null_mut();
    // SAFETY: valid GUIDs and out pointer.
    check(unsafe { CoCreateInstance(&clsid, null_mut(), CLSCTX_INPROC_SERVER, &iid, &mut obj) }, "CoCreateInstance")?;
    let dlg = Com(obj);
    // SAFETY: both dialog interfaces start with IFileDialog; the strings
    // and filter arrays live until the dialog is closed.
    unsafe {
        let v = dlg.vtbl::<IFileDialogVtbl>();
        let mut opts = 0;
        check((v.GetOptions)(dlg.0, &mut opts), "GetOptions")?;
        opts |= FOS_FORCEFILESYSTEM;
        opts |= match kind {
            DialogKind::Open if d.multiple => FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_ALLOWMULTISELECT,
            DialogKind::Open => FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST,
            DialogKind::Folder => FOS_PICKFOLDERS | FOS_PATHMUSTEXIST,
            DialogKind::Save => FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST,
        };
        check((v.SetOptions)(dlg.0, opts), "SetOptions")?;
        if !d.title.is_empty() {
            (v.SetTitle)(dlg.0, wide(&d.title).as_ptr());
        }
        if !d.accept_label.is_empty() {
            (v.SetOkButtonLabel)(dlg.0, wide(&d.accept_label).as_ptr());
        }
        // filters: "Notes" -> "*.txt;*.md" (MIME types are skipped)
        let filters: Vec<(Vec<u16>, Vec<u16>)> = d
            .filters
            .iter()
            .filter(|_| kind != DialogKind::Folder)
            .map(|f| (f.name.clone(), f.patterns.iter().filter(|p| !p.contains('/')).cloned().collect::<Vec<_>>().join(";")))
            .filter(|(_, spec)| !spec.is_empty())
            .map(|(name, spec)| (wide(name), wide(spec)))
            .collect();
        let specs: Vec<COMDLG_FILTERSPEC> = filters.iter().map(|(n, s)| COMDLG_FILTERSPEC { pszName: n.as_ptr(), pszSpec: s.as_ptr() }).collect();
        if !specs.is_empty() {
            check((v.SetFileTypes)(dlg.0, specs.len() as u32, specs.as_ptr()), "SetFileTypes")?;
            (v.SetFileTypeIndex)(dlg.0, 1);
        }
        if kind == DialogKind::Save {
            if !d.name.is_empty() {
                (v.SetFileName)(dlg.0, wide(&d.name).as_ptr());
            }
            // a typed name without an extension gets the first filter's
            let ext = d.filters.first().and_then(|f| f.patterns.first()).and_then(|p| p.strip_prefix("*.")).filter(|e| !e.contains(['*', '?']));
            if let Some(ext) = ext {
                (v.SetDefaultExtension)(dlg.0, wide(ext).as_ptr());
            }
        }
        if let Some(folder) = &d.folder {
            let mut item = null_mut();
            if SHCreateItemFromParsingName(wide(folder).as_ptr(), null_mut(), &IID_ISHELL_ITEM, &mut item) >= 0 {
                let item = Com(item);
                (v.SetFolder)(dlg.0, item.0);
            }
        }
        let owner = match d.parent {
            ParentWindow::Win32(h) => h,
            _ => 0,
        };
        let hr = (v.Show)(dlg.0, owner);
        if hr == HRESULT_CANCELLED {
            return Ok(Vec::new());
        }
        check(hr, "the file dialog")?;
        if kind == DialogKind::Save {
            let mut item = null_mut();
            check((v.GetResult)(dlg.0, &mut item), "GetResult")?;
            return Ok(item_path(&Com(item)).into_iter().collect());
        }
        let mut items = null_mut();
        check((dlg.vtbl::<IFileOpenDialogVtbl>().GetResults)(dlg.0, &mut items), "GetResults")?;
        let items = Com(items);
        let av = items.vtbl::<IShellItemArrayVtbl>();
        let mut count = 0;
        check((av.GetCount)(items.0, &mut count), "GetCount")?;
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            let mut item = null_mut();
            if (av.GetItemAt)(items.0, i, &mut item) >= 0 {
                paths.extend(item_path(&Com(item)));
            }
        }
        Ok(paths)
    }
}

/// The file system path of a shell item.
fn item_path(item: &Com) -> Option<PathBuf> {
    let mut p = null_mut();
    // SAFETY: an IShellItem; the string is freed with CoTaskMemFree.
    unsafe {
        if (item.vtbl::<IShellItemVtbl>().GetDisplayName)(item.0, SIGDN_FILESYSPATH, &mut p) < 0 || p.is_null() {
            return None;
        }
        let path = PathBuf::from(from_wide(p));
        CoTaskMemFree(p.cast());
        Some(path)
    }
}
