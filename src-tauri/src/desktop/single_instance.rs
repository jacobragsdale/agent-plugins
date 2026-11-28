//! One Agent Plugins per signed-in session. A second launch, which is often
//! a link from the marketplace portal, hands what it was started with to the
//! one already running and exits.

use interprocess::local_socket::{
    prelude::*, GenericNamespaced, ListenerOptions, Stream, ToNsName,
};
use std::io::{BufRead, BufReader, Write};
use std::time::Duration;

/// What a later launch asks of the running app: come forward, and open this
/// link if it carried one. The text is the launch's raw argument; the
/// running app parses it as strictly as its own.
pub(crate) struct Activation {
    pub(crate) link: Option<String>,
}

pub(crate) enum Claim {
    /// This is the only instance. Later launches arrive on the receiver.
    First(futures::channel::mpsc::UnboundedReceiver<Activation>),
    /// Another instance took what this one was started with.
    HandedOver,
}

/// The channel's name. A pipe's name is shared by everyone on the computer,
/// and a virtual desktop host has many people signed in at once, so it names
/// the person and their session.
fn channel_name() -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let user = user
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect::<String>();
    format!("agent-plugins-{user}-{}", session())
}

#[cfg(windows)]
fn session() -> u32 {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    let mut session = 0;
    // SAFETY: `session` outlives the call, which only writes to it.
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    session
}

#[cfg(not(windows))]
fn session() -> u32 {
    0
}

/// Claims the session for this process, or hands `link` to the instance that
/// already has it.
pub(crate) fn claim(link: Option<&str>) -> Claim {
    let name = channel_name();
    let listen = |overwrite: bool| {
        let name = name.as_str().to_ns_name::<GenericNamespaced>()?;
        ListenerOptions::new()
            .name(name)
            .try_overwrite(overwrite)
            .create_sync()
    };
    let listener = match listen(false) {
        Ok(listener) => listener,
        Err(_) => {
            if hand_over(&name, link) {
                return Claim::HandedOver;
            }
            // Nobody answered: a name left behind by an instance that died.
            match listen(true) {
                Ok(listener) => listener,
                Err(error) => {
                    // Running without the lock beats not running at all.
                    eprintln!("Could not claim the Agent Plugins instance lock: {error}");
                    return Claim::First(futures::channel::mpsc::unbounded().1);
                }
            }
        }
    };
    let (sender, receiver) = futures::channel::mpsc::unbounded();
    let spawned = std::thread::Builder::new()
        .name("agent-plugins-instance".to_string())
        .spawn(move || {
            for connection in listener.incoming().flatten() {
                let mut line = String::new();
                // A launch that connects and says nothing still means "come forward".
                let _ = BufReader::new(connection).read_line(&mut line);
                let link = Some(line.trim().to_string()).filter(|link| !link.is_empty());
                if sender.unbounded_send(Activation { link }).is_err() {
                    break;
                }
            }
        });
    if let Err(error) = spawned {
        eprintln!("Could not listen for later launches of Agent Plugins: {error}");
    }
    Claim::First(receiver)
}

fn hand_over(name: &str, link: Option<&str>) -> bool {
    // The first instance may still be starting, or busy with another launch;
    // give it a moment.
    let mut unanswered = 0;
    for _ in 0..10 {
        let connected = name
            .to_ns_name::<GenericNamespaced>()
            .and_then(Stream::connect);
        match connected {
            Ok(mut stream) => {
                let sent =
                    writeln!(stream, "{}", link.unwrap_or_default()).and_then(|()| stream.flush());
                return sent.is_ok();
            }
            // Nobody is listening behind the name. On macOS that is how every
            // start after the first finds it: the name is a file, which
            // outlives the app. Waiting out the full second here would add
            // that second to each of those starts.
            Err(error) if nobody_listens(&error) => {
                unanswered += 1;
                if unanswered == 3 {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    false
}

fn nobody_listens(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        error.kind(),
        ErrorKind::ConnectionRefused | ErrorKind::NotFound
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_up_at_once_on_a_name_nobody_listens_behind() {
        let started = std::time::Instant::now();
        assert!(!hand_over("agent-plugins-test-nobody-listens", None));
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn a_later_launch_reaches_the_first() {
        // Not the real name: an Agent Plugins running on this computer has that.
        let name = format!("agent-plugins-test-{}", std::process::id());
        let listener = ListenerOptions::new()
            .name(
                name.as_str()
                    .to_ns_name::<GenericNamespaced>()
                    .expect("name"),
            )
            .create_sync()
            .expect("listener");
        let later = std::thread::spawn({
            let name = name.clone();
            move || hand_over(&name, Some("agent-plugins://open/sam/review"))
        });
        let connection = listener.incoming().next().expect("launch").expect("stream");
        let mut line = String::new();
        BufReader::new(connection)
            .read_line(&mut line)
            .expect("line");
        assert_eq!(line.trim(), "agent-plugins://open/sam/review");
        assert!(later.join().expect("later launch"));
    }

    #[test]
    fn names_the_channel_for_one_person_in_one_session() {
        let name = channel_name();
        assert!(name.starts_with("agent-plugins-"));
        assert!(
            name.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
            "{name}"
        );
    }
}
