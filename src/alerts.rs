//! OAuth в системном браузере. Отдельная сессия на каждый сервис.
//! В конфиг и сообщения аватара не попадают ни токены, ни параметры входа.
const WIDGET_SOCKET: &str = "wss://socket.donationalerts.com/socket.io/?EIO=3&transport=websocket";
mod history;
mod live;
pub(crate) mod widget;
use history::Journal;

use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, mpsc::Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, CRYPT_INTEGER_BLOB,
    CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

use crate::{config, counter, hub::SharedHub, win};

#[derive(Clone, Copy, PartialEq, Default)]
enum Provider {
    #[default]
    Da,
    Twitch,
}

impl Provider {
    fn key(self) -> &'static str {
        match self {
            Self::Da => "da",
            Self::Twitch => "twitch",
        }
    }

    // Публичные ID приложения Vox Stream Avatar. Client Secret здесь не используется.
    fn client(self) -> &'static str {
        match self {
            Self::Da => option_env!("VOX_DA_CLIENT_ID").unwrap_or("24398"),
            Self::Twitch => {
                option_env!("VOX_TWITCH_CLIENT_ID").unwrap_or("vxehdfck0a4fly8nuxnjdg6n2y5gr4")
            }
        }
    }

    fn path(self) -> std::path::PathBuf {
        config::app_dir().join(format!("{}.dpapi", self.key()))
    }

    fn login(self, port: u16, state: &str) -> String {
        let client = self.client();
        let (endpoint, host, scope) = match self {
            Self::Da => (
                "https://www.donationalerts.com/oauth/authorize",
                "127.0.0.1",
                "oauth-user-show%20oauth-donation-subscribe%20oauth-donation-index",
            ),
            Self::Twitch => (
                "https://id.twitch.tv/oauth2/authorize",
                "localhost",
                "moderator%3Aread%3Afollowers%20channel%3Aread%3Asubscriptions",
            ),
        };
        let redirect = format!("http%3A%2F%2F{host}%3A{port}%2Foauth%2F{}", self.key());
        format!(
            "{endpoint}?client_id={client}&redirect_uri={redirect}&response_type=token&scope={scope}&state={state}"
        )
    }

    fn status(self, hub: &SharedHub, text: &str, can_logout: bool, ok: bool) {
        let key = self.key();
        if hub.last(key).is_none_or(|last| last["text"] != text) {
            log(&format!("{key} · {text}"));
        }
        hub.sticky(
            key,
            json!({"t":"integration","service":key,"text":text,"ok":ok,
                "canLogout":can_logout || self.path().exists()})
            .to_string(),
        );
    }
}

/// Журнал для разбора пропущенных событий: связь, номер события, источник и число
/// оверлеев. Без ников зрителей, сумм, текста и ключей.
fn log(line: &str) {
    use std::io::Write;
    static FILE: Mutex<()> = Mutex::new(());
    if cfg!(test) {
        return;
    }
    let _guard = FILE.lock().unwrap();
    let path = config::app_dir().join("events.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{} · {line}", win::local_time());
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Credentials {
    client: String,
    token: String,
}

fn protect(input: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    let src = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().ok()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut dst = CRYPT_INTEGER_BLOB::default();
    // DPAPI выделяет выходной буфер через LocalAlloc. Ключ привязан к пользователю Windows.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &src,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        } else {
            CryptUnprotectData(
                &src,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        };
        if ok == 0 || dst.pbData.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(dst.pbData, dst.cbData as usize).to_vec();
        LocalFree(dst.pbData.cast());
        Some(bytes)
    }
}

struct Pending {
    state: String,
    started: Instant,
}

struct Connection {
    provider: Provider,
    pending: Option<Pending>,
    journal: Journal,
    // После выхода даже запоздавший ответ сети не может вернуть старый токен на диск.
    active: Arc<Mutex<bool>>,
}

pub struct Connections {
    hub: SharedHub,
    port: u16,
    services: [Connection; 2],
}

impl Connections {
    pub fn new(hub: SharedHub, port: u16) -> Self {
        let services = [Provider::Da, Provider::Twitch].map(|provider| {
            let mut connection = Connection {
                provider,
                pending: None,
                active: Arc::default(),
                journal: Arc::new(Mutex::new(history::History::new(provider))),
            };
            provider.status(&hub, "Не подключено", false, false);
            let path = provider.path();
            if path.exists() {
                let saved: Option<Credentials> = std::fs::read(path)
                    .ok()
                    .and_then(|b| protect(&b, false))
                    .and_then(|b| serde_json::from_slice(&b).ok());
                if let Some(auth) = saved {
                    if provider.client() != auth.client {
                        provider.status(&hub, "Войдите заново для подключения Vox", false, false);
                    } else {
                        connection.start(&hub, auth, None);
                    }
                } else {
                    provider.status(
                        &hub,
                        "Не удалось прочитать вход. Подключитесь заново.",
                        false,
                        false,
                    );
                }
            }
            if !*connection.active.lock().unwrap() {
                connection.link_only(&hub);
            }
            connection
        });
        Self {
            hub,
            port,
            services,
        }
    }

    pub fn callback(&mut self, v: &Value, reply: Sender<Value>) {
        let reject = |text: &str| {
            let _ = reply.send(json!({"ok":false, "text":text}));
        };
        let Some(conn) = self
            .services
            .iter_mut()
            .find(|c| v["service"] == c.provider.key())
        else {
            return reject("Неизвестный сервис.");
        };
        if !conn.pending.as_ref().is_some_and(|p| v["state"] == p.state) {
            return reject("Этот запрос входа уже недействителен. Повторите вход из Vox.");
        }
        let pending = conn.pending.take().unwrap();
        let token = v["token"].as_str().unwrap_or("");
        let p = conn.provider;
        if pending.started.elapsed() > Duration::from_secs(600)
            || token.is_empty()
            || token.len() > 16384
            || !token.bytes().all(|b| b.is_ascii_graphic())
        {
            let text = "Вход отменён или истёк. Повторите вход.";
            if let Some(previous) = self.hub.last(p.key()).filter(|s| s["ok"] == true) {
                self.hub.send(true, &previous.to_string());
            } else {
                p.status(&self.hub, text, false, false);
            }
            return reject(text);
        }
        conn.start(
            &self.hub,
            Credentials {
                client: p.client().to_owned(),
                token: token.to_owned(),
            },
            Some(reply),
        );
    }

    pub fn command(&mut self, v: &Value) {
        let Some(conn) = self
            .services
            .iter_mut()
            .find(|c| v["service"] == c.provider.key())
        else {
            return;
        };
        let p = conn.provider;
        let hub = &self.hub;
        match v["action"].as_str() {
            Some("linkVoice" | "unlinkVoice" | "markStandard" | "resetStandard")
                if p == Provider::Da =>
            {
                hub.da_voice.command(hub, v);
            }
            Some("login") => {
                if self.port != 7710 {
                    return p.status(
                        hub,
                        "Для входа нужен порт 7710. Верните его в config.json и перезапустите Vox.",
                        false,
                        false,
                    );
                }
                let mut bytes = [0u8; 32];
                if unsafe {
                    BCryptGenRandom(
                        null_mut(),
                        bytes.as_mut_ptr(),
                        32,
                        BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                    )
                } != 0
                {
                    return p.status(hub, "Не удалось начать вход", false, false);
                }
                let state = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
                let mut url = p.login(self.port, &state);
                if p == Provider::Twitch && p.path().exists() {
                    url.push_str("&force_verify=true");
                }
                conn.pending = Some(Pending {
                    state,
                    started: Instant::now(),
                });
                if win::shell_open(url) {
                    hub.send(
                        true,
                        &json!({"t":"integration","service":p.key(),
                        "text":"Завершите вход в браузере","canLogout":true,"ok":false})
                        .to_string(),
                    );
                } else {
                    conn.pending = None;
                    p.status(hub, "Не удалось открыть браузер", false, false);
                }
            }
            Some("logout") => {
                conn.pending = None;
                conn.stop(hub);
                if p == Provider::Da {
                    hub.da_voice.close(hub, true);
                }
                if let Err(e) = std::fs::remove_file(history::cache_path(p))
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    hub.send(true,&json!({"t":"eventNote","text":"Не удалось удалить локальную историю событий."}).to_string());
                }
                let text = match std::fs::remove_file(p.path()) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        "Не удалось удалить сохранённый вход"
                    }
                    _ => "Отключено",
                };
                p.status(hub, text, false, false);
                conn.link_only(hub);
            }
            Some(action @ ("refresh" | "older")) if action == "refresh" || p == Provider::Da => {
                if *conn.active.lock().unwrap() {
                    let mut history = conn.journal.lock().unwrap();
                    if action == "older" {
                        history.older = true;
                    } else {
                        history.refresh = true;
                    }
                } else {
                    conn.journal.lock().unwrap().failed(
                        hub,
                        if p == Provider::Da {
                            "Подключите DonationAlerts для загрузки истории."
                        } else {
                            "Подключите Twitch для загрузки фолловеров."
                        },
                    );
                }
            }
            Some(action @ ("replay" | "replayCat")) => {
                let id = v["id"].as_str().unwrap_or_default();
                let history = conn.journal.lock().unwrap();
                let found = if action == "replayCat" {
                    p == Provider::Da && history.replay_with(id, hub, true)
                } else {
                    history.replay(id, hub)
                };
                if !found {
                    hub.send(
                        true,
                        &json!({"t":"eventNote","text":"События уже нет в истории."}).to_string(),
                    );
                }
            }
            Some("test") => {
                let mut event = match v["kind"].as_str() {
                    Some("donation") => {
                        // Локальный тест проходит через тот же разбор, что и настоящее событие.
                        let raw = json!({"id":0,"name":"Donations","username":"Лис","amount":250,
                            "currency":"RUB","message_type":"text","message":"На рыбку для кота!"});
                        let Some((_, event)) = live::donation(&raw) else {
                            return;
                        };
                        event
                    }
                    Some("follow") => json!({"t":"alert","kind":"follow","name":"Лис"}),
                    Some("sub") => json!({"t":"alert","kind":"sub","name":"Лис"}),
                    Some("resub") => json!({"t":"alert","kind":"resub","name":"Лис"}),
                    Some("raid") => json!({"t":"alert","kind":"raid","name":"Лис","viewers":42}),
                    _ => return,
                };
                event["service"] = p.key().into();
                hub.alert(event);
            }
            _ => {}
        }
    }
}

impl Connection {
    fn stop(&self, hub: &SharedHub) {
        *self.active.lock().unwrap() = false;
        // Сначала закрываем канал оповещений, чтобы он не дописал донат в очищенный журнал.
        if self.provider == Provider::Da {
            hub.da_voice.close(hub, false);
        }
        self.journal.lock().unwrap().clear(hub);
        hub.clear_alerts(Some(self.provider.key()));
    }

    /// Без входа донаты принимаем по ссылке оповещений DA, если её подключили.
    fn link_only(&self, hub: &SharedHub) {
        if self.provider == Provider::Da {
            self.journal
                .lock()
                .unwrap()
                .open(hub, history::cache_path(self.provider), "");
            hub.da_voice.begin(hub, None, self.journal.clone());
        }
    }

    fn start(&mut self, hub: &SharedHub, auth: Credentials, reply: Option<Sender<Value>>) {
        self.stop(hub);
        // У завершающегося сетевого потока остаётся только старый журнал.
        self.journal = Arc::new(Mutex::new(history::History::new(self.provider)));
        self.active = Arc::new(Mutex::new(true));
        let active = self.active.clone();
        let hub = hub.clone();
        let provider = self.provider;
        let journal = self.journal.clone();
        if provider == Provider::Da {
            journal.lock().unwrap().open(&hub, history::cache_path(provider), &auth.token);
            hub.da_voice.begin(&hub, Some(&auth.token), journal.clone());
        }
        thread::spawn(move || live::run(provider, auth, hub, active, reply, journal));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credentials_round_trip() {
        let encrypted = protect(b"test-token", true).unwrap();
        assert_ne!(encrypted, b"test-token");
        assert_eq!(protect(&encrypted, false).unwrap(), b"test-token");
    }

    #[test]
    fn client_id_and_redirects_are_provider_specific() {
        for (p, redirect, scope) in [
            (
                Provider::Da,
                "127.0.0.1%3A7710%2Foauth%2Fda",
                "oauth-donation-index",
            ),
            (
                Provider::Twitch,
                "localhost%3A7710%2Foauth%2Ftwitch",
                "moderator%3Aread%3Afollowers",
            ),
        ] {
            let client = p.client();
            assert!(!client.is_empty());
            assert!(client.bytes().all(|b| b.is_ascii_alphanumeric()));
            let url = p.login(7710, "random");
            assert!(url.contains(&format!("?client_id={client}&")));
            assert!(url.contains(&format!("redirect_uri=http%3A%2F%2F{redirect}&")));
            assert!(url.contains("response_type=token") && url.contains(scope));
            assert!(!url.contains("client_secret"));
            assert!(url.ends_with("&state=random"));
        }
    }

    #[test]
    fn incompatible_port_does_not_open_an_invalid_redirect() {
        let mut connections = Connections {
            hub: SharedHub::default(),
            port: 8810,
            services: [Provider::Da, Provider::Twitch].map(|provider| Connection {
                provider,
                active: Arc::default(),
                journal: Arc::new(Mutex::new(history::History::new(provider))),
                pending: None,
            }),
        };
        connections.command(&json!({"action":"login","service":"da"}));
        assert!(connections.services[0].pending.is_none());
        assert!(
            connections.hub.last("da").unwrap()["text"]
                .as_str()
                .unwrap()
                .contains("7710")
        );
    }

    #[test]
    fn callback_requires_pending_state() {
        let mut connections = Connections {
            hub: SharedHub::default(),
            port: 7710,
            services: [Provider::Da, Provider::Twitch].map(|provider| Connection {
                provider,
                active: Arc::default(),
                journal: Arc::new(Mutex::new(history::History::new(provider))),
                pending: Some(Pending {
                    state: "expected".into(),
                    started: Instant::now(),
                }),
            }),
        };
        let mut v = json!({"action":"callback","service":"da","state":"bad","token":"ignored"});
        let (tx, rx) = std::sync::mpsc::channel();
        connections.callback(&v, tx);
        assert_eq!(rx.recv().unwrap()["ok"], false);
        assert!(connections.services[0].pending.is_some());
        v["state"] = "expected".into();
        v["token"] = "".into();
        let (tx, rx) = std::sync::mpsc::channel();
        connections.callback(&v, tx);
        assert_eq!(rx.recv().unwrap()["ok"], false);
        assert!(connections.services[0].pending.is_none());
        assert!(connections.services[1].pending.is_some());
        assert!(connections.hub.last("da").unwrap().get("token").is_none());
    }
}
