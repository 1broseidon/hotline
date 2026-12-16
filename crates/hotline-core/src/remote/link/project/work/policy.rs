//! Commit one private file, so a failed audit write cannot silently grant access.
use super::*;
use crate::contract::DeskWorkScope;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    pub(super) mode: DeskMode,
    #[serde(default)]
    admission: Option<String>,
    #[serde(default)]
    pub(super) changes: Vec<Change>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Change {
    old: DeskMode,
    new: DeskMode,
    pub(super) at: i64,
    pub(super) by: String,
}

impl Saved {
    pub(super) fn read(root: &Path, admission: Option<String>) -> Result<Self, String> {
        let mut saved: Self = match crate::credentials::private_read(&root.join(FILE)) {
            Ok(file) => match serde_json::from_reader(file) {
                Ok(saved) => saved,
                Err(_) => {
                    return Ok(Self {
                        mode: DeskMode::Never,
                        ..Self::default()
                    });
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    admission,
                    ..Self::default()
                });
            }
            Err(_) => return Err(UNREADABLE.into()),
        };
        if saved.admission.is_some() && admission.is_none() {
            // A temporarily unavailable list must not erase a durable binding.
            return Err(UNREADABLE.into());
        }
        if saved.admission != admission {
            // A legacy file cannot prove which Space made this choice.
            // An old Never stays in force. Never carry an unbound Always into a Space.
            saved.changes.clear();
            if saved.mode == DeskMode::Always {
                saved.mode = DeskMode::Ask;
            }
            saved.admission = admission;
            saved.write(root)?;
        }
        Ok(saved)
    }

    fn write(&self, root: &Path) -> Result<(), String> {
        atomic_write(
            &root.join(FILE),
            &serde_json::to_vec(self).map_err(message)?,
        )
        .map_err(message)
    }

    pub(super) fn change(&mut self, root: &Path, mode: DeskMode, by: &str) -> Result<(), String> {
        self.changes.push(Change {
            old: self.mode,
            new: mode,
            at: now_ms(),
            by: by.chars().take(128).collect(),
        });
        self.changes.drain(..self.changes.len().saturating_sub(20));
        self.mode = mode;
        self.write(root)
    }
}

impl Remote {
    pub(super) fn policy(&self) -> Result<Saved, String> {
        let admission = self.membership().and_then(|(_, list, key)| {
            Some(format!("{}/{}", list.root(), list.trusts(&key)?.admission))
        });
        Saved::read(&self.root, admission)
    }

    pub(super) fn work_scope(&self) -> Option<DeskWorkScope> {
        let (space, _, _) = self.membership()?;
        Some(DeskWorkScope {
            space: space.name,
            account: account(),
            server: self.served.is_some(),
        })
    }
}

#[cfg(unix)]
fn uid() -> libc::uid_t {
    // SAFETY: geteuid takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

#[cfg(unix)]
fn privileged(server: bool, effective_user: libc::uid_t) -> bool {
    server && effective_user == 0
}

pub(super) fn privileged_server(server: bool) -> bool {
    #[cfg(unix)]
    {
        privileged(server, uid())
    }
    #[cfg(not(unix))]
    {
        let _ = server;
        false
    }
}

#[cfg(unix)]
fn account() -> String {
    let id = uid();
    let mut buffer = vec![0u8; 16384];
    let mut user = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut entry = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes the entry into user and its strings into
    // buffer. Both are live until the name has been copied.
    unsafe {
        if libc::getpwuid_r(
            id,
            user.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &raw mut entry,
        ) == 0
            && !entry.is_null()
            && !(*entry).pw_name.is_null()
        {
            return std::ffi::CStr::from_ptr((*entry).pw_name)
                .to_string_lossy()
                .into_owned();
        }
    }
    format!("user {id}")
}

#[cfg(not(unix))]
fn account() -> String {
    std::env::var("USERNAME").unwrap_or_else(|_| "the signed-in user".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_manually_started_server_cannot_accept_work_as_root() {
        assert!(privileged(true, 0));
        assert!(!privileged(true, 1001));
    }

    #[test]
    fn only_an_always_bound_to_this_admission_survives_restart() {
        let tmp = tempfile::tempdir().unwrap();
        atomic_write(&tmp.path().join(FILE), br#"{"mode":"always"}"#).unwrap();
        let mut saved = Saved::read(tmp.path(), Some("a".into())).unwrap();
        assert_eq!(saved.mode, DeskMode::Ask);
        saved.change(tmp.path(), DeskMode::Always, "Local").unwrap();
        for _ in 0..2 {
            assert_eq!(
                Saved::read(tmp.path(), Some("a".into())).unwrap().mode,
                DeskMode::Always
            );
        }
        assert_eq!(
            Saved::read(tmp.path(), Some("b".into())).unwrap().mode,
            DeskMode::Ask
        );
        assert_eq!(
            Saved::read(tmp.path(), Some("a".into())).unwrap().mode,
            DeskMode::Ask
        );
    }

    #[test]
    fn setting_and_history_commit_together_or_neither_does() {
        let tmp = tempfile::tempdir().unwrap();
        let mut saved = Saved::default();
        for n in 0..25 {
            saved
                .change(
                    tmp.path(),
                    if n % 2 == 0 {
                        DeskMode::Never
                    } else {
                        DeskMode::Ask
                    },
                    &format!("Phone {n}"),
                )
                .unwrap();
        }
        let mut saved = Saved::read(tmp.path(), None).unwrap();
        assert_eq!(saved.changes.len(), 20);
        assert_eq!(saved.changes.last().unwrap().by, "Phone 24");
        assert!(
            saved
                .change(&tmp.path().join(FILE), DeskMode::Always, "Unavailable")
                .is_err()
        );
        assert_eq!(Saved::read(tmp.path(), None).unwrap().mode, DeskMode::Never);
    }
}
