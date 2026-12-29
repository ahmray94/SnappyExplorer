use std::path::PathBuf;

use snappy_core::{QuickIcon, QuickPlace};
use windows::core::GUID;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Profile, FOLDERID_Videos, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};

fn resolve_known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.as_ptr().cast()));
        s.map(PathBuf::from).filter(|p| p.exists())
    }
}

pub fn known_places() -> Vec<QuickPlace> {
    let specs = [
        ("Home", &FOLDERID_Profile, QuickIcon::Home),
        ("Desktop", &FOLDERID_Desktop, QuickIcon::Desktop),
        ("Downloads", &FOLDERID_Downloads, QuickIcon::Downloads),
        ("Documents", &FOLDERID_Documents, QuickIcon::Documents),
        ("Pictures", &FOLDERID_Pictures, QuickIcon::Pictures),
        ("Music", &FOLDERID_Music, QuickIcon::Music),
        ("Videos", &FOLDERID_Videos, QuickIcon::Videos),
    ];

    let mut out = Vec::with_capacity(specs.len());
    for (name, guid, icon) in specs {
        if let Some(path) = resolve_known(guid) {
            out.push(QuickPlace {
                name: name.to_string(),
                path,
                icon,
            });
        }
    }
    out
}
