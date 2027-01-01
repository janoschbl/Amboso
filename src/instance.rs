//! One window per user. A second start hands its errand to the first and leaves.
//!
//! That is what makes a notification clickable after its popup is gone: the desktop keeps a command
//! to run, not a connection to the app that sent it.

use std::path::PathBuf;
use std::sync::OnceLock;

/// The link of a notification that stands for several.
pub const INBOX: &str = "amboso:inbox";

/// What another start of the app, or a click on a notification, asks for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Errand {
    /// Page to open. Empty to only come to the front.
    pub link: String,
    /// Notification that counts as read once the page is open, or 0.
    pub notification: i64,
    /// The account it is for. Empty for whoever is open.
    pub account: String,
}

impl Errand {
    /// `amboso --open <link> [--notification <id>] [--account <key>]`.
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        let mut errand = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--open" => errand.link = args.next().unwrap_or_default(),
                "--account" => errand.account = args.next().unwrap_or_default(),
                "--notification" => {
                    errand.notification = args.next().and_then(|id| id.parse().ok()).unwrap_or_default();
                }
                _ => {}
            }
        }
        errand
    }

    /// The command that does this errand, for a desktop that runs one on a click.
    pub fn command(&self) -> Option<Vec<String>> {
        static EXE: OnceLock<Option<String>> = OnceLock::new();
        // An update replaces the file under a running app, which Linux then reports as deleted.
        let exe = EXE.get_or_init(|| {
            let path = std::env::current_exe().ok()?.into_os_string().into_string().ok()?;
            Some(path.strip_suffix(" (deleted)").map(str::to_owned).unwrap_or(path))
        });
        let mut command = Vec::new();
        // A test instance with settings of its own must not wake the real one.
        if let Ok(dir) = std::env::var("AMBOSO_CONFIG_DIR") {
            command.extend(["env".to_owned(), format!("AMBOSO_CONFIG_DIR={dir}")]);
        }
        command.push(exe.clone()?);
        if !self.link.is_empty() {
            command.extend(["--open".to_owned(), self.link.clone()]);
        }
        if self.notification != 0 {
            command.extend(["--notification".to_owned(), self.notification.to_string()]);
        }
        if !self.account.is_empty() {
            command.extend(["--account".to_owned(), self.account.clone()]);
        }
        Some(command)
    }

    fn line(&self) -> String {
        format!("{} {}\t{}\n", self.notification, self.link, self.account)
    }

    fn parse(line: &str) -> Option<Self> {
        let (id, link) = line.strip_suffix('\n')?.split_once(' ')?;
        let (link, account) = link.split_once('\t').unwrap_or((link, ""));
        Some(Self { link: link.to_owned(), notification: id.parse().ok()?, account: account.to_owned() })
    }
}

fn socket_path() -> PathBuf {
    use sha2::{Digest as _, Sha256};
    let config = crate::store::config_dir();
    let hash = Sha256::digest(config.as_os_str().as_encoded_bytes());
    let name = format!("amboso-{:02x}{:02x}{:02x}{:02x}.sock", hash[0], hash[1], hash[2], hash[3]);
    std::env::var_os("XDG_RUNTIME_DIR").map_or(config, PathBuf::from).join(name)
}

/// `false` if a running app took the errand, so this one has nothing left to do. Otherwise this is
/// the app from now on, and later errands arrive in `inbox`.
#[cfg(unix)]
pub fn claim(errand: &Errand, inbox: impl Fn(Errand) + Send + 'static) -> bool {
    claim_at(&socket_path(), errand, inbox)
}

#[cfg(unix)]
fn claim_at(path: &std::path::Path, errand: &Errand, inbox: impl Fn(Errand) + Send + 'static) -> bool {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};

    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // One start after the other: two at once would both find nobody, and then both stay.
    let gate = std::fs::File::create(path.with_extension("lock"));
    let _gate = gate.and_then(|gate| gate.lock().map(|()| gate));
    if let Ok(mut running) = UnixStream::connect(path)
        && running.write_all(errand.line().as_bytes()).is_ok()
    {
        return false;
    }
    // Nobody answers, so what is left there belongs to an app that is gone.
    let _ = std::fs::remove_file(path);
    match UnixListener::bind(path) {
        Ok(listener) => {
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut line = String::new();
                    if BufReader::new(stream.take(4096)).read_line(&mut line).is_ok()
                        && let Some(errand) = Errand::parse(&line)
                    {
                        inbox(errand);
                    }
                }
            });
        }
        Err(error) => eprintln!("amboso: notifications can only be opened while running: {error}"),
    }
    true
}

#[cfg(not(unix))]
pub fn claim(_: &Errand, _: impl Fn(Errand) + Send + 'static) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::Errand;

    #[test]
    fn errands_survive_the_way() {
        let link = "https://x.org/git/o/r/pulls/3#issuecomment-9".to_owned();
        for errand in [
            Errand::default(),
            Errand { link: link.clone(), ..Errand::default() },
            Errand { link: link.clone(), notification: 42, ..Errand::default() },
            Errand { link, notification: 42, account: "me@https://x.org/git".into() },
            Errand { notification: 7, ..Errand::default() },
        ] {
            assert_eq!(Errand::parse(&errand.line()), Some(errand.clone()));
            // The same errand comes out of its own command line.
            assert_eq!(Errand::from_args(errand.command().unwrap()), errand);
        }
        assert_eq!(Errand::parse("half a li"), None);
        // From a program that was started before an update.
        let old = Errand { link: "https://x.org/o/r".into(), notification: 3, ..Errand::default() };
        assert_eq!(Errand::parse("3 https://x.org/o/r\n"), Some(old));
    }

    /// Started several times at once, such as by a double click: exactly one stays, and it gets what
    /// the others were asked to do.
    #[test]
    #[cfg(unix)]
    fn of_many_starts_one_stays() {
        use std::sync::{Barrier, atomic::AtomicUsize, atomic::Ordering};
        let dir = std::env::temp_dir().join(format!("amboso-claim-{}", std::process::id()));
        for round in 0..50 {
            let path = dir.join(format!("{round}.sock"));
            if round % 2 == 0 {
                // What an app that has crashed leaves behind: nobody answers there. A socket that was
                // just closed would do, but a program that another test starts can hold it open.
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, "").unwrap();
            }
            let (start, stayed) = (Barrier::new(4), AtomicUsize::new(0));
            let (sender, inbox) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                for number in 0..4 {
                    let (sender, path, start, stayed) = (sender.clone(), &path, &start, &stayed);
                    scope.spawn(move || {
                        let errand = Errand { notification: number + 1, ..Errand::default() };
                        start.wait();
                        if super::claim_at(path, &errand, move |errand| drop(sender.send(errand))) {
                            stayed.fetch_add(1, Ordering::Relaxed);
                        }
                    });
                }
            });
            assert_eq!(stayed.into_inner(), 1, "apps that run after start {round}");
            for _ in 0..3 {
                inbox.recv_timeout(std::time::Duration::from_secs(5)).expect("an errand was lost");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
