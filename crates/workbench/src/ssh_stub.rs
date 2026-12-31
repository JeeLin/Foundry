#![cfg(any(test, feature = "test-support"))]
//! In-process SSH/SFTP server used by connector tests. It accepts password or
//! public-key auth, provides a PTY shell that echoes input, and exposes an
//! in-memory SFTP directory.

use russh::keys::decode_secret_key;
use russh::server::{Auth, ChannelOpenHandle, Msg, Server as _, Session};
use russh::{Channel, ChannelId, Pty};
use russh_sftp::protocol::{
    Data, File, FileAttributes, FileMode, Handle, Name, OpenFlags, Status, StatusCode, Version,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Disconnect {
    None,
    PasswordAuth,
    PublicKeyAuth,
    ChannelOpen,
    Subsystem,
}

#[derive(Clone, Copy)]
pub struct SshStubOptions {
    pub accept_password: bool,
    pub accept_key: bool,
    pub reject_pty: bool,
    pub reject_shell: bool,
    pub reject_subsystem: bool,
    pub disconnect: Disconnect,
}

impl Default for SshStubOptions {
    fn default() -> Self {
        Self {
            accept_password: true,
            accept_key: true,
            reject_pty: false,
            reject_shell: false,
            reject_subsystem: false,
            disconnect: Disconnect::None,
        }
    }
}

#[derive(Clone)]
struct StubServer {
    options: SshStubOptions,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

impl russh::server::Server for StubServer {
    type Handler = StubSession;

    fn new_client(&mut self, _: Option<SocketAddr>) -> Self::Handler {
        StubSession {
            options: self.options,
            files: self.files.clone(),
            channels: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

struct StubSession {
    options: SshStubOptions,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    channels: Arc<Mutex<HashMap<ChannelId, Channel<Msg>>>>,
}

impl russh::server::Handler for StubSession {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, _password: &str) -> Result<Auth, Self::Error> {
        if self.options.disconnect == Disconnect::PasswordAuth {
            return Err(russh::Error::Disconnect);
        }
        if self.options.accept_password {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn auth_publickey(
        &mut self,
        _user: &str,
        _key: &russh::keys::PublicKey,
    ) -> Result<Auth, Self::Error> {
        if self.options.disconnect == Disconnect::PublicKeyAuth {
            return Err(russh::Error::Disconnect);
        }
        if self.options.accept_key {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.options.disconnect == Disconnect::ChannelOpen {
            return Err(russh::Error::Disconnect);
        }
        self.channels.lock().await.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.options.reject_pty {
            session.channel_failure(channel)?;
        } else {
            session.channel_success(channel)?;
        }
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.options.reject_shell {
            session.channel_failure(channel)?;
        } else {
            session.channel_success(channel)?;
        }
        Ok(())
    }

    async fn channel_eof(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.close(channel)?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if data == b"hangup" {
            return Err(russh::Error::Disconnect);
        }
        if data == b"close" {
            session.close(channel)?;
        } else {
            session.data(channel, data.to_vec())?;
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.options.disconnect == Disconnect::Subsystem {
            return Err(russh::Error::Disconnect);
        }
        if self.options.reject_subsystem || name != "sftp" {
            session.channel_failure(channel_id)?;
            return Ok(());
        }
        let channel = self
            .channels
            .lock()
            .await
            .remove(&channel_id)
            .expect("subsystem channel exists");
        let session_handler = SftpSession {
            files: self.files.clone(),
            listed: false,
        };
        session.channel_success(channel_id)?;
        russh_sftp::server::run(channel.into_stream(), session_handler).await;
        Ok(())
    }
}

struct SftpSession {
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    listed: bool,
}

impl russh_sftp::server::Handler for SftpSession {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        if path.contains("missing") {
            return Err(StatusCode::NoSuchFile);
        }
        self.listed = false;
        Ok(Handle { id, handle: path })
    }

    async fn readdir(&mut self, id: u32, _handle: String) -> Result<Name, Self::Error> {
        if self.listed {
            return Err(StatusCode::Eof);
        }
        self.listed = true;
        let mut files = vec![
            File::new("..", FileAttributes::default()),
            File::new(".", FileAttributes::default()),
        ];
        files.push(File::new(
            "sub",
            FileAttributes {
                permissions: Some(FileMode::DIR.bits() | 0o755),
                mtime: Some(1_700_000_000),
                ..Default::default()
            },
        ));
        let guard = self.files.lock().await;
        for (name, data) in guard.iter() {
            files.push(File::new(
                name.clone(),
                FileAttributes {
                    size: Some(data.len() as u64),
                    permissions: Some(FileMode::REG.bits() | 0o644),
                    mtime: Some(1_700_000_000),
                    ..Default::default()
                },
            ));
        }
        Ok(Name { id, files })
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        if filename.contains("denied") {
            return Err(StatusCode::PermissionDenied);
        }
        if pflags.contains(OpenFlags::WRITE) {
            let mut guard = self.files.lock().await;
            guard.entry(filename.clone()).or_default();
        }
        Ok(Handle {
            id,
            handle: filename,
        })
    }

    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        if handle.contains("readfail") {
            return Err(StatusCode::Failure);
        }
        let guard = self.files.lock().await;
        let data = guard.get(&handle).ok_or(StatusCode::NoSuchFile)?;
        let start = offset as usize;
        if start >= data.len() {
            return Err(StatusCode::Eof);
        }
        let end = (start + len as usize).min(data.len());
        Ok(Data {
            id,
            data: data[start..end].to_vec(),
        })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        if handle.contains("writefail") {
            return Err(StatusCode::Failure);
        }
        let mut guard = self.files.lock().await;
        let target = guard.entry(handle).or_default();
        let start = offset as usize;
        if target.len() < start + data.len() {
            target.resize(start + data.len(), 0);
        }
        target[start..start + data.len()].copy_from_slice(&data);
        Ok(Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".to_string(),
            language_tag: "en-US".to_string(),
        })
    }

    async fn close(&mut self, id: u32, _handle: String) -> Result<Status, Self::Error> {
        Ok(Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".to_string(),
            language_tag: "en-US".to_string(),
        })
    }
}

pub struct SshStub {
    pub port: u16,
    pub files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

const HOST_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\nQyNTUxOQAAACCKtRKCK2q2cqTbEasM1BpLK5QW8Di8BolUlmDHJs/t3AAAAJhxuiXOcbol\nzgAAAAtzc2gtZWQyNTUxOQAAACCKtRKCK2q2cqTbEasM1BpLK5QW8Di8BolUlmDHJs/t3A\nAAAEAoBtggKA+zos+8ktIXKN+22v7wO7tK+em6YZCI1rhfPIq1EoIrarZypNsRqwzUGksr\nlBbwOLwGiVSWYMcmz+3cAAAAEnJvb3RAVk0tNC00LWRlYmlhbgECAw==\n-----END OPENSSH PRIVATE KEY-----\n";

fn host_key() -> russh::keys::PrivateKey {
    decode_secret_key(HOST_KEY, None).unwrap()
}

pub fn host_key_fingerprint() -> String {
    host_key()
        .public_key()
        .fingerprint(russh::keys::HashAlg::Sha256)
        .to_string()
}

pub async fn start(options: SshStubOptions) -> SshStub {
    let files = Arc::new(Mutex::new(HashMap::new()));
    files
        .lock()
        .await
        .insert("a.txt".to_string(), b"hello".to_vec());
    let server = StubServer {
        options,
        files: files.clone(),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = Arc::new(russh::server::Config {
        auth_rejection_time: std::time::Duration::from_millis(1),
        auth_rejection_time_initial: Some(std::time::Duration::from_millis(0)),
        keys: vec![host_key()],
        ..Default::default()
    });
    tokio::spawn(serve_ssh(server, config, listener));
    SshStub { port, files }
}

#[rustfmt::skip]
async fn serve_ssh(mut server: StubServer, config: Arc<russh::server::Config>, listener: tokio::net::TcpListener) { let _ = server.run_on_socket(config, &listener).await; }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unimplemented_operation_reports_unsupported() {
        let session = SftpSession {
            files: Arc::new(Mutex::new(HashMap::new())),
            listed: false,
        };
        assert_eq!(
            <SftpSession as russh_sftp::server::Handler>::unimplemented(&session),
            StatusCode::OpUnsupported
        );
    }
}
