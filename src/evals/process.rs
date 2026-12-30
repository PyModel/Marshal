//! Run a child under a deadline and leave none of its descendants behind.
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    process::{Child, Command, ExitStatus, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

/// A child that leads its own process group. Dropping the value kills and reaps the group.
pub(crate) struct Group {
    child: Child,
    #[cfg(unix)]
    reaper: Child,
}

impl Group {
    #[cfg(unix)]
    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        use std::os::unix::process::CommandExt;
        let mut child = command.process_group(0).spawn()?;
        // A separate group no longer receives the terminal's Ctrl-C. The reaper kills it as
        // soon as this pipe closes, which also happens when marshal itself is interrupted.
        // Every /bin/sh builtin accepts this spelling of kill; dash rejects `-KILL --`.
        let reaper = Command::new("/bin/sh")
            .args(["-c", "read _; kill -s KILL -- \"-$1\"", "reaper"])
            .arg(child.id().to_string())
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match reaper {
            Ok(reaper) => Ok(Self { child, reaper }),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(err)
            }
        }
    }

    #[cfg(not(unix))]
    pub(crate) fn spawn(command: &mut Command) -> io::Result<Self> {
        Ok(Self {
            child: command.spawn()?,
        })
    }

    pub(crate) fn child(&mut self) -> &mut Child {
        &mut self.child
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            drop(self.reaper.stdin.take());
            let _ = self.reaper.wait();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) struct Captured {
    /// `None` when the deadline passed first.
    pub(crate) status: Option<ExitStatus>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

/// Spool every stream to a file, so that a full pipe can never block the deadline.
pub(crate) fn run(
    command: &mut Command,
    input: Option<&str>,
    timeout: Duration,
) -> io::Result<Captured> {
    let stdin = match input {
        Some(text) => {
            let mut file = tempfile::tempfile()?;
            file.write_all(text.as_bytes())?;
            file.rewind()?;
            file.into()
        }
        None => Stdio::null(),
    };
    let stdout = tempfile::tempfile()?;
    let stderr = tempfile::tempfile()?;
    let mut group = Group::spawn(
        command
            .stdin(stdin)
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?),
    )?;
    let status = group.child().wait_timeout(timeout)?;
    drop(group);
    Ok(Captured {
        status,
        stdout: read(stdout)?,
        stderr: read(stderr)?,
    })
}

fn read(mut file: File) -> io::Result<Vec<u8>> {
    file.rewind()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}
