use super::*;
use std::io::{ErrorKind, Read};
use std::net::{TcpStream, ToSocketAddrs};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

pub(super) type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
type Result<T> = std::result::Result<T, &'static str>;
const ACCESS: &str = "Нет доступа. Подключитесь заново.";
const OFFLINE: &str = "Нет связи. Повторяю подключение…";
const INVALID: &str = "Неожиданный ответ сервиса. Повторяю подключение…";
const VALIDATE: &str = "https://id.twitch.tv/oauth2/validate";
const TWITCH: &str = "wss://eventsub.wss.twitch.tv/ws";
const DONATIONS: &str = "https://www.donationalerts.com/api/v1/alerts/donations";
const DA: &str = "wss://centrifugo.donationalerts.com/connection/websocket";

struct Session {
    provider: Provider,
    auth: Credentials,
    hub: SharedHub,
    active: Arc<Mutex<bool>>,
    save: bool,
    reply: Option<Sender<Value>>,
    journal: Journal,
    history_at: Option<Instant>,
    requested_at: Option<Instant>,
    history_ok: bool,
    http: ureq::Agent,
}

pub(super) fn run(
    provider: Provider,
    auth: Credentials,
    hub: SharedHub,
    active: Arc<Mutex<bool>>,
    reply: Option<Sender<Value>>,
    journal: Journal,
) {
    let mut s = Session {
        provider,
        auth,
        hub,
        active,
        save: reply.is_some(),
        journal,
        history_at: None,
        requested_at: None,
        history_ok: false,
        reply,
        http: ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(12))
            .build(),
    };
    // Журнал DA уже открыт: канал оповещений пишет в него независимо от этого потока.
    if provider == Provider::Twitch {
        let active = s.active.lock().unwrap();
        if *active {
            s.journal
                .lock()
                .unwrap()
                .open(&s.hub, history::cache_path(provider), &s.auth.token);
        }
    }
    let mut delay = 3;
    let mut failed = false;
    while s.running() {
        // После ошибки оставляем её на виду, пока связь не восстановится.
        if !s.history_ok && !failed {
            s.status("Подключаюсь…", false);
        }
        if provider == Provider::Da {
            s.sync_history(false);
        }
        let start = Instant::now();
        let result = match provider {
            Provider::Da => s.donations(),
            Provider::Twitch => s.twitch(),
        };
        if let Err(message) = result {
            failed = true;
            if s.history_ok {
                s.connected("Донаты через историю · восстанавливаю прямую связь", true);
            } else {
                let backup = provider == Provider::Da && s.hub.da_voice.online();
                s.status(
                    match (backup, message) {
                        (false, _) => message,
                        (true, ACCESS) => {
                            "Вход не работает. Войдите заново. Пока принимаю донаты по ссылке оповещений."
                        }
                        (true, _) => {
                            "Нет связи с API. Повторяю подключение… Пока принимаю донаты по ссылке оповещений."
                        }
                    },
                    false,
                );
                if let Some(reply) = s.reply.take() {
                    let _ = reply.send(json!({"ok":false,"text":message}));
                }
                if message == ACCESS && provider == Provider::Twitch {
                    let mut active = s.active.lock().unwrap();
                    if *active {
                        *active = false;
                        s.journal.lock().unwrap().failed(
                            &s.hub,
                            "Для получения новых событий войдите в Twitch заново.",
                        );
                    }
                    break;
                }
            }
        }
        if start.elapsed().as_secs() > 60 {
            delay = 3;
        }
        for _ in 0..delay {
            if !s.running() {
                return;
            }
            thread::sleep(Duration::from_secs(1));
            if provider == Provider::Da {
                s.sync_history(false);
            }
        }
        delay = (delay * 2).min(60);
    }
}

impl Session {
    fn running(&self) -> bool {
        *self.active.lock().unwrap()
    }

    fn status(&self, text: &str, ok: bool) {
        let active = self.active.lock().unwrap();
        if *active {
            self.provider.status(&self.hub, text, true, ok);
        }
    }

    fn connected(&mut self, text: &str, complete: bool) {
        let active = self.active.lock().unwrap();
        if !*active {
            return;
        }
        let mut status = text.to_owned();
        if self.save {
            let saved = serde_json::to_vec(&self.auth)
                .ok()
                .and_then(|b| protect(&b, true))
                .and_then(|b| counter::write_atomic(&self.provider.path(), &b).ok());
            if saved.is_none() {
                status.push_str(" · Не удалось сохранить вход");
            } else {
                self.save = false;
            }
        }
        let ok = complete && !self.save;
        self.provider.status(&self.hub, &status, true, ok);
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(json!({"ok":ok,"text":status}));
        }
    }

    fn emit(&self, id: String, event: Value) {
        let active = self.active.lock().unwrap();
        if *active {
            self.journal.lock().unwrap().live(id, event, &self.hub);
        }
    }

    fn request(&self, url: &str, body: Option<Value>) -> Result<Value> {
        self.dated(url, body).map(|(body, _)| body)
    }

    fn dated(&self, url: &str, body: Option<Value>) -> Result<(Value, Option<u64>)> {
        if !self.running() {
            return Err(OFFLINE);
        }
        Self::fetch(&self.http, self.provider, &self.auth, url, body)
    }

    fn fetch(
        http: &ureq::Agent,
        provider: Provider,
        auth: &Credentials,
        url: &str,
        body: Option<Value>,
    ) -> Result<(Value, Option<u64>)> {
        let method = if body.is_some() { "POST" } else { "GET" };
        let scheme = if url == VALIDATE { "OAuth" } else { "Bearer" };
        let mut req = http
            .request(method, url)
            .set("Authorization", &format!("{scheme} {}", auth.token))
            .set("Accept", "application/json");
        if provider == Provider::Twitch {
            req = req.set("Client-Id", &auth.client);
        }
        let response = match body {
            Some(data) => req
                .set("Content-Type", "application/json")
                .send_string(&data.to_string()),
            None => req.call(),
        }
        .map_err(|e| match e {
            ureq::Error::Status(401 | 403, _) => ACCESS,
            ureq::Error::Status(400 | 422, _) => INVALID,
            _ => OFFLINE,
        })?;
        if !(200..300).contains(&response.status()) {
            return Err(INVALID);
        }
        let date = response.header("Date").and_then(http_date);
        serde_json::from_reader(response.into_reader().take(1 << 20))
            .map(|body| (body, date))
            .map_err(|_| INVALID)
    }

    fn sync_history(&mut self, live: bool) {
        if self.requested_at.is_some_and(|t| t.elapsed().as_secs() < 2) {
            return;
        }
        let age = self
            .history_at
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(u64::MAX);
        let interval = if live { 30 } else { 10 };
        let page = {
            let mut journal = self.journal.lock().unwrap();
            if age < interval && !journal.refresh && !journal.older {
                return;
            }
            // Чтение архива не должно откладывать сверку свежих донатов.
            if age >= interval || journal.refresh {
                1
            } else {
                journal.request_page()
            }
        };
        let response = self.dated(&format!("{DONATIONS}?page={page}"), None);
        self.requested_at = Some(Instant::now());
        if page == 1 {
            self.history_at = self.requested_at;
        }
        let Ok(active) = self.active.lock() else {
            return;
        };
        if !*active {
            return;
        }
        let mut history = self.journal.lock().unwrap();
        let was_ok = self.history_ok;
        let ok = match response {
            Ok((body, date)) => {
                history.server_time(date);
                apply_history(&body, page, &mut history, &self.hub)
            }
            Err(err) => {
                let reason = match err {
                    ACCESS => "Для доступа к истории войдите через DonationAlerts заново.",
                    _ if page > 1 => "Не удалось загрузить старые донаты. Попробуйте ещё раз.",
                    _ => "История временно недоступна. Повторю автоматически.",
                };
                history.failed(&self.hub, reason);
                false
            }
        };
        if page == 1 {
            if !ok {
                history.refresh = false;
            }
            self.history_ok = ok;
        }
        drop(history);
        drop(active);
        if !live && self.history_ok && !was_ok {
            self.connected("Донаты через историю · подключаю прямые события", true);
        }
    }

    fn donations(&mut self) -> Result<()> {
        let profile = self.request("https://www.donationalerts.com/api/v1/user/oauth", None)?;
        let user = &profile["data"];
        let login = user["code"].as_str().unwrap_or_default();
        let account = user["id"].as_u64().ok_or(INVALID)?;
        let channel = format!("$alerts:donation_{account}");
        {
            let active = self.active.lock().unwrap();
            if *active {
                self.hub.da_voice.account(&self.hub, account);
            }
        }
        let token = user["socket_connection_token"].as_str().ok_or(INVALID)?;
        let mut ws = socket(DA)?;
        ws.send(Message::text(
            json!({"params":{"token":token},"id":1}).to_string(),
        ))
        .map_err(|_| OFFLINE)?;
        let mut subscribed = false;
        let mut ready = false;
        let mut last_ping = Instant::now();
        let mut last_received = Instant::now();
        let handshake = Instant::now();
        while self.running() {
            if ready {
                self.sync_history(true);
            }
            if last_received.elapsed().as_secs() > 75
                || (!ready && handshake.elapsed().as_secs() > 20)
            {
                return Err(OFFLINE);
            }
            if last_ping.elapsed().as_secs() >= 25 {
                ws.send(Message::Ping(Default::default()))
                    .map_err(|_| OFFLINE)?;
                last_ping = Instant::now();
            }
            let Some(frame) = read(&mut ws)? else {
                continue;
            };
            last_received = Instant::now();
            for line in frame.lines() {
                let v: Value = serde_json::from_str(line).map_err(|_| INVALID)?;
                if !v["error"].is_null() {
                    return Err(INVALID);
                }
                let result = &v["result"];
                match v["id"].as_u64() {
                    Some(1) if !subscribed => {
                        let client = result["client"].as_str().ok_or(INVALID)?;
                        let signed = self.request(
                            "https://www.donationalerts.com/api/v1/centrifuge/subscribe",
                            Some(json!({"client":client,"channels":[channel]})),
                        )?;
                        let grant = &signed["channels"][0];
                        if grant["channel"] != channel {
                            return Err(ACCESS);
                        }
                        let token = grant["token"].as_str().ok_or(ACCESS)?;
                        let subscribe =
                            json!({"params":{"channel":channel,"token":token},"method":1,"id":2});
                        ws.send(Message::text(subscribe.to_string()))
                            .map_err(|_| OFFLINE)?;
                        subscribed = true;
                    }
                    _ if subscribed && !ready && subscription_confirmed(&v, &channel) => {
                        ready = true;
                        self.connected(&format!("Донаты подключены · {login}"), true);
                    }
                    _ if ready && result["channel"] == channel => {
                        if result["type"] == 3 {
                            return Err(OFFLINE);
                        }
                        if let Some((id, event)) = publication(result) {
                            let active = self.active.lock().unwrap();
                            if *active {
                                self.journal.lock().unwrap().live(id, event, &self.hub);
                            }
                        } else if result.pointer("/data/data").is_some() && self.running() {
                            // Не терять уведомление молча. Запросить сверку без записи содержимого.
                            self.journal.lock().unwrap().refresh = true;
                            self.hub.send(
                                true,
                                &json!({"t":"eventNote","text":
                                "Не удалось прочитать уведомление DonationAlerts. Сверяю историю…"})
                                .to_string(),
                            );
                        }
                    }
                    _ if v == json!({}) => ws.send(Message::text("{}")).map_err(|_| OFFLINE)?,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<(String, String)> {
        let valid = self.request(VALIDATE, None)?;
        if valid["client_id"] != self.auth.client {
            return Err(ACCESS);
        }
        Ok((
            valid["user_id"].as_str().ok_or(ACCESS)?.to_owned(),
            valid["login"].as_str().unwrap_or_default().to_owned(),
        ))
    }

    // Один запрос после входа и по кнопке. Не блокируем чтение EventSub.
    fn sync_followers(&mut self, uid: &str) {
        if self.requested_at.is_some_and(|t| t.elapsed().as_secs() < 3) {
            return;
        }
        {
            let mut history = self.journal.lock().unwrap();
            if history.loading || (self.requested_at.is_some() && !history.refresh) {
                return;
            }
            history.loading = true;
            history.refresh = false;
        }
        self.requested_at = Some(Instant::now());
        let url = format!(
            "https://api.twitch.tv/helix/channels/followers?broadcaster_id={uid}&first=100"
        );
        let (http, auth) = (self.http.clone(), self.auth.clone());
        let (active, journal, hub) = (self.active.clone(), self.journal.clone(), self.hub.clone());
        thread::spawn(move || {
            let response =
                Self::fetch(&http, Provider::Twitch, &auth, &url, None).and_then(|(v, _)| followers(&v));
            let running = active.lock().unwrap();
            if !*running {
                return;
            }
            let mut history = journal.lock().unwrap();
            history.loading = false;
            match response {
                Ok(items) => history.followers(items, &hub),
                Err(ACCESS) => {
                    history.failed(&hub, "Для загрузки фолловеров войдите в Twitch заново.")
                }
                Err(_) => history.failed(&hub, "Не удалось обновить фолловеров. Повторите позже."),
            }
        });
    }

    fn twitch(&mut self) -> Result<()> {
        let (uid, login) = self.validate()?;
        let mut checked = Instant::now();
        let (mut ws, id, mut timeout) = self.welcome(TWITCH)?;
        let mut missing = vec![];
        for (kind, version, condition, label) in [
            (
                "channel.follow",
                "2",
                json!({"broadcaster_user_id":uid,"moderator_user_id":uid}),
                "фолловеры",
            ),
            (
                "channel.subscribe",
                "1",
                json!({"broadcaster_user_id":uid}),
                "подписки",
            ),
            (
                "channel.subscription.message",
                "1",
                json!({"broadcaster_user_id":uid}),
                "продления",
            ),
            (
                "channel.raid",
                "1",
                json!({"to_broadcaster_user_id":uid}),
                "рейды",
            ),
        ] {
            let body = json!({"type":kind,"version":version,"condition":condition,
                "transport":{"method":"websocket","session_id":id}});
            match self.request(
                "https://api.twitch.tv/helix/eventsub/subscriptions",
                Some(body),
            ) {
                Ok(body) if confirmed_twitch(&body, kind, &id) => {}
                Ok(_) | Err(ACCESS | INVALID) => missing.push(label),
                Err(e) => return Err(e),
            }
        }
        if missing.len() == 4 {
            return Err(ACCESS);
        }
        if missing.is_empty() {
            self.connected(
                &format!("Twitch · {login} · все 4 события подключены"),
                true,
            );
        } else {
            self.connected(
                &format!("Twitch · {login} · недоступны — {}", missing.join(", ")),
                false,
            );
        }
        let mut last = Instant::now();
        while self.running() {
            self.sync_followers(&uid);
            if checked.elapsed().as_secs() >= 3500 {
                if self.validate()?.0 != uid {
                    return Err(ACCESS);
                }
                checked = Instant::now();
            }
            if last.elapsed() > timeout {
                return Err(OFFLINE);
            }
            let Some(frame) = read(&mut ws)? else {
                continue;
            };
            if frame.is_empty() {
                continue;
            }
            last = Instant::now();
            let v: Value = serde_json::from_str(&frame).map_err(|_| INVALID)?;
            match v["metadata"]["message_type"].as_str() {
                Some("notification") => {
                    if let Some((id, event)) = twitch_event(&v) {
                        self.emit(id, event);
                    }
                }
                Some("session_reconnect") => {
                    let url = v["payload"]["session"]["reconnect_url"]
                        .as_str()
                        .ok_or(INVALID)?;
                    // Twitch переносит подписки после приветствия новой сессии.
                    (ws, _, timeout) = self.welcome(url)?;
                    last = Instant::now();
                }
                Some("revocation") => return Err(ACCESS),
                _ => {}
            }
        }
        Ok(())
    }

    fn welcome(&self, url: &str) -> Result<(Socket, String, Duration)> {
        let mut ws = socket(url)?;
        let started = Instant::now();
        while self.running() && started.elapsed().as_secs() < 15 {
            let Some(msg) = read(&mut ws)? else { continue };
            let v: Value = serde_json::from_str(&msg).map_err(|_| INVALID)?;
            if v["metadata"]["message_type"] != "session_welcome" {
                return Err(INVALID);
            }
            let session = &v["payload"]["session"];
            let id = session["id"].as_str().ok_or(INVALID)?;
            let seconds = session["keepalive_timeout_seconds"]
                .as_u64()
                .unwrap_or(10)
                .min(600);
            return Ok((ws, id.to_owned(), Duration::from_secs(seconds + 3)));
        }
        Err(OFFLINE)
    }
}

pub(super) fn socket(url: &str) -> Result<Socket> {
    let uri = url.parse::<tungstenite::http::Uri>().map_err(|_| INVALID)?;
    let host = uri.authority().ok_or(INVALID)?.as_str();
    if uri.scheme_str() != Some("wss")
        || (url != super::WIDGET_SOCKET
            && !matches!(
                host,
                "centrifugo.donationalerts.com" | "eventsub.wss.twitch.tv"
            ))
    {
        return Err(INVALID);
    }
    let tcp = (host, 443)
        .to_socket_addrs()
        .map_err(|_| OFFLINE)?
        .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(6)).ok())
        .ok_or(OFFLINE)?;
    let timeout = Some(Duration::from_secs(10));
    tcp.set_read_timeout(timeout).map_err(|_| OFFLINE)?;
    tcp.set_write_timeout(timeout).map_err(|_| OFFLINE)?;
    let control = tcp.try_clone().map_err(|_| OFFLINE)?;
    let (ws, _) = tungstenite::client_tls(url, tcp).map_err(|_| OFFLINE)?;
    control
        .set_read_timeout(Some(Duration::from_secs(1)))
        .map_err(|_| OFFLINE)?;
    Ok(ws)
}

pub(super) fn read(ws: &mut Socket) -> Result<Option<String>> {
    match ws.read() {
        Ok(Message::Text(t)) => Ok(Some(t.to_string())),
        Ok(Message::Pong(_)) => Ok(Some(String::new())),
        Ok(Message::Close(_)) => Err(OFFLINE),
        Ok(_) => Ok(None),
        Err(tungstenite::Error::Io(e))
            if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
        {
            Ok(None)
        }
        Err(_) => Err(OFFLINE),
    }
}

// Centrifugo подтверждает запрос по id. В документации DA также показано
// уведомление о входе в канал (type=1) без id запроса.
fn subscription_confirmed(v: &Value, channel: &str) -> bool {
    let result = &v["result"];
    if !v["error"].is_null() || !result.is_object() {
        return false;
    }
    (v["id"] == 2 && result.get("channel").is_none_or(|name| name == channel))
        || (result["type"] == 1 && result["channel"] == channel)
}

fn apply_history(body: &Value, page: u64, history: &mut history::History, hub: &SharedHub) -> bool {
    let Some(rows) = body["data"].as_array() else {
        history.failed(hub, "DonationAlerts вернул неизвестный формат истории.");
        return false;
    };
    let batch: Vec<_> = rows.iter().filter_map(donation).collect();
    let skipped = rows.len() - batch.len();
    if skipped > 0 && batch.is_empty() {
        // Не устанавливать начальную границу истории по ошибочному пустому снимку.
        history.failed(hub, "DonationAlerts вернул записи, но Vox не распознал ни одного доната. Проверьте обновления Vox.");
        return false;
    }
    history.sync(batch, page, &body["meta"], hub);
    if skipped > 0 {
        history.failed(
            hub,
            &format!("Не удалось прочитать часть записей DonationAlerts ({skipped})."),
        );
    }
    true
}

fn publication(result: &Value) -> Option<(String, Value)> {
    let data = result.get("data")?;
    let payload = data.get("data").unwrap_or(data);
    donation(payload.get("data").unwrap_or(payload))
}

pub(super) fn donation(d: &Value) -> Option<(String, Value)> {
    // В документации REST — "donation", в реальных публикациях DA встречается "Donations".
    if let Some(name) = d.get("name").and_then(Value::as_str) {
        let name = name.trim();
        if !name.eq_ignore_ascii_case("donation") && !name.eq_ignore_ascii_case("donations") {
            return None;
        }
    }
    let id = match &d["id"] {
        Value::Number(n) => n.as_u64()?.to_string(),
        Value::String(s) if !s.trim().is_empty() => s.trim().to_owned(),
        _ => return None,
    };
    let amount = match &d["amount"] {
        Value::Number(n) => n.to_string(),
        Value::String(s) if !s.trim().is_empty() => s.trim().to_owned(),
        _ => return None,
    };
    // Виджет присылает «100.00», API — 100.
    let amount = amount
        .strip_suffix(".00")
        .or_else(|| amount.strip_suffix(".0"))
        .unwrap_or(&amount);
    let date = ["created_at", "date_created", "date_paid"]
        .iter()
        .find_map(|key| d[key].as_str())
        .unwrap_or("");
    let currency = d["currency"].as_str()?;
    let body = &d["message"];
    let message_type = d["message_type"]
        .as_str()
        .or_else(|| body["type"].as_str())
        .unwrap_or("")
        .trim();
    let message = if message_type.is_empty() || message_type.eq_ignore_ascii_case("text") {
        body.as_str()
            .or_else(|| body["content"].as_str())
            .or_else(|| body["text"].as_str())
            .unwrap_or("")
            .trim()
    } else {
        ""
    };
    Some((
        id,
        json!({"t":"alert","kind":"donation","name":d["username"].as_str().unwrap_or(""),
        "recording":message_type.eq_ignore_ascii_case("audio"),
        "date":date,"at":d["created_at_ts"].as_u64(),
        "amount":format!("{amount} {currency}"),"message":message.chars().take(4096).collect::<String>()}),
    ))
}

// «Sat, 28 Sep 2019 11:19:57 GMT» → секунды от 1970 года. Часы и пояс этого ПК не важны.
fn http_date(text: &str) -> Option<u64> {
    let mut parts = text.split_ascii_whitespace().skip(1);
    let day: i64 = parts.next()?.parse().ok()?;
    let name = parts.next()?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|m| *m == name)? as i64
        + 1;
    let year: i64 = parts.next()?.parse().ok()?;
    let mut clock = parts.next()?.split(':').map(|n| n.parse::<i64>().ok());
    let (h, m, s) = (clock.next()??, clock.next()??, clock.next()??);
    if !(1970..=9999).contains(&year) || !(1..=31).contains(&day) {
        return None;
    }
    let days = win::days_from_civil(year, month, day);
    (days * 86400 + h * 3600 + m * 60 + s).try_into().ok()
}

fn confirmed_twitch(body: &Value, kind: &str, session: &str) -> bool {
    body["data"].as_array().is_some_and(|items| {
        items.iter().any(|entry| {
            entry["status"] == "enabled"
                && entry["type"] == kind
                && entry["transport"]["method"] == "websocket"
                && entry["transport"]["session_id"] == session
        })
    })
}

// Helix и EventSub сообщают об одном фоллове с разной точностью времени.
fn follow(e: &Value) -> Option<(String, Value)> {
    let user = e["user_id"].as_str()?;
    let date = e["followed_at"].as_str()?;
    let key = format!("follow-{user}-{}", date.get(..19)?);
    Some((
        key,
        json!({"t":"alert","kind":"follow","name":e["user_name"].as_str()?, "date":date}),
    ))
}

fn followers(body: &Value) -> Result<Vec<(String, Value)>> {
    let rows = body["data"].as_array().ok_or(INVALID)?;
    if rows.is_empty() && body["total"].as_u64().unwrap_or_default() > 0 {
        return Err(ACCESS);
    }
    rows.iter().map(|row| follow(row).ok_or(INVALID)).collect()
}

fn twitch_event(v: &Value) -> Option<(String, Value)> {
    let id = v["metadata"]["message_id"].as_str()?.to_owned();
    let e = &v["payload"]["event"];
    let (kind, name) = match v["metadata"]["subscription_type"].as_str()? {
        "channel.follow" => {
            if let Some(item) = follow(e) {
                return Some(item);
            }
            ("follow", &e["user_name"])
        }
        "channel.subscribe" => ("sub", &e["user_name"]),
        "channel.subscription.message" => ("resub", &e["user_name"]),
        "channel.raid" => ("raid", &e["from_broadcaster_user_name"]),
        _ => return None,
    };
    Some((
        id,
        json!({"t":"alert","kind":kind,"date":v["metadata"]["message_timestamp"],"name":name.as_str()?,"gift":e["is_gift"]==true,"viewers":e["viewers"].as_u64()}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Проверка TLS и WebSocket обоих сервисов без токенов"]
    fn public_alert_sockets() {
        for url in [TWITCH, DA] {
            let mut ws = socket(url).unwrap_or_else(|e| panic!("{url}: {e}"));
            if url == TWITCH {
                let started = Instant::now();
                loop {
                    if let Some(frame) = read(&mut ws).unwrap() {
                        let message: Value = serde_json::from_str(&frame).unwrap();
                        assert_eq!(message["metadata"]["message_type"], "session_welcome");
                        break;
                    }
                    assert!(started.elapsed().as_secs() < 10, "Нет приветствия Twitch");
                }
            }
            println!("{url}: OK");
            let _ = ws.close(None);
        }
    }

    #[test]
    #[ignore = "Публичное приветствие виджета DA, без авторизации"]
    fn public_widget_handshake() {
        let mut ws = socket(super::super::WIDGET_SOCKET).unwrap();
        let start = Instant::now();
        let mut opened = false;
        while start.elapsed().as_secs() < 12 {
            let Some(frame) = read(&mut ws).unwrap() else {
                continue;
            };
            if let Some(text) = frame.strip_prefix('0') {
                let info: Value = serde_json::from_str(text).unwrap();
                opened = info["pingInterval"].as_u64().is_some();
            } else if frame == "40" && opened {
                println!("DA widget: Engine.IO open and Socket.IO ready");
                let _ = ws.close(None);
                return;
            }
        }
        panic!("Нет подтверждения Socket.IO");
    }

    #[test]
    fn donation_channel_confirmation_and_payload() {
        let channel = "$alerts:donation_3";
        let join = json!({"result":{"type":1,"channel":channel,"data":{"info":{"user":"3"}}}});
        assert!(subscription_confirmed(&join, channel));
        assert!(!subscription_confirmed(&join, "$alerts:donation_4"));
        assert!(subscription_confirmed(
            &json!({"id":2,"result":{}}),
            channel
        ));
        assert!(!subscription_confirmed(
            &json!({"id":2,"error":{"code":103}}),
            channel
        ));
        assert!(publication(&join["result"]).is_none());
        let d = json!({"id":"100","name":"donation","amount":"25.50","currency":"RUB"});
        for payload in [d.clone(), json!({"data":d})] {
            let frame = json!({"channel":channel,"data":{"data":payload}});
            let (id, alert) = publication(&frame).unwrap();
            assert_eq!(id, "100");
            assert_eq!(alert["amount"], "25.50 RUB");
        }
    }

    #[test]
    fn server_clock_is_read_from_the_response() {
        assert_eq!(
            http_date("Sat, 28 Sep 2019 11:19:57 GMT"),
            Some(1_569_669_597)
        );
        assert_eq!(http_date("Thu, 01 Jan 1970 00:00:09 GMT"), Some(9));
        for bad in ["", "28 Sep 2019", "Sat, 28 Foo 2019 11:19:57 GMT", "Sat, x Sep 2019 1:2:3"] {
            assert_eq!(http_date(bad), None);
        }
    }

    #[test]
    fn da_plural_donations_from_socket_and_history() {
        // DA Centrifugo возвращает также "Donations", в примере REST — "donation".
        let data = json!({"id":809,"name":"Donations","username":"Лис","amount":27,
            "currency":"RUB","message_type":"text","message":"На рыбку",
            "created_at":"2026-12-19 18:47:00","is_shown":1,"shown_at":null});
        let frame = json!({"channel":"$alerts:donation_3","data":{"data":data}});
        let (id, alert) = publication(&frame).expect("оповещение DA не должно теряться");
        assert_eq!(id, "809");
        assert_eq!(alert["name"], "Лис");
        assert_eq!(alert["amount"], "27 RUB");
        assert_eq!(donation(&data), Some((id, alert)));
    }

    #[test]
    fn history_and_websocket_share_the_same_id_and_manual_replay() {
        let hub = SharedHub::default();
        let (_, overlay) = hub.add(crate::hub::Kind::Avatar);
        let mut history = history::History::default();
        let row = |id: u64| {
            json!({"id":id,"name":"Donations","username":"Лис",
            "amount":id,"currency":"RUB","message_type":"text","message":"Скрыто"})
        };
        assert!(apply_history(
            &json!({"data":[row(5)]}),
            1,
            &mut history,
            &hub
        ));
        assert!(overlay.try_recv().is_err());
        assert!(history.replay("5", &hub));
        assert!(overlay.try_recv().unwrap().contains("5 RUB"));
        let (id, alert) = publication(&json!({"data":{"data":row(8)}})).unwrap();
        history.live(id, alert, &hub);
        assert!(overlay.try_recv().unwrap().contains("8 RUB"));
        assert!(apply_history(
            &json!({"data":[row(8),row(7)]}),
            1,
            &mut history,
            &hub
        ));
        assert!(overlay.try_recv().unwrap().contains("7 RUB"));
        assert!(apply_history(
            &json!({"data":[row(8),row(7),row(6)]}),
            1,
            &mut history,
            &hub
        ));
        assert!(overlay.try_recv().unwrap().contains("6 RUB"));
        assert!(overlay.try_recv().is_err());
    }

    #[test]
    fn malformed_history_is_not_a_successful_empty_baseline() {
        let hub = SharedHub::default();
        let (_, overlay) = hub.add(crate::hub::Kind::Avatar);
        let mut history = history::History::default();
        assert!(!apply_history(
            &json!({"data":[{"unexpected":1}]}),
            1,
            &mut history,
            &hub
        ));
        assert!(
            !hub.last("donations").unwrap()["note"]
                .as_str()
                .unwrap()
                .is_empty()
        );
        let valid = json!({"id":"24","name":"DONATIONS","amount":7,"currency":"RUB"});
        assert!(apply_history(
            &json!({"data":[valid,{}]}),
            1,
            &mut history,
            &hub
        ));
        assert!(overlay.try_recv().is_err());
        assert!(history.replay("24", &hub));
        assert!(overlay.try_recv().unwrap().contains("7 RUB"));
    }

    #[test]
    fn donation_text_only() {
        let mut d = json!({"id":30530030,"name":"donation","username":"Лис","amount":500,"currency":"RUB","message_type":"text","message":"Рыбка"});
        let (id, alert) = donation(&d).unwrap();
        assert_eq!(id, "30530030");
        assert_eq!(alert["message"], "Рыбка");
        assert_eq!(alert["amount"], "500 RUB");
        d["message_type"] = Value::Null;
        let long = "Рыбка! ".repeat(100);
        d["message"] = json!(long);
        assert_eq!(donation(&d).unwrap().1["message"], long.trim());
        d["message"] = json!({"type":"TEXT","content":"Привет! 🌊"});
        assert_eq!(donation(&d).unwrap().1["message"], "Привет! 🌊");
        d["message"] = json!({"type":"audio","content":"voice"});
        assert_eq!(donation(&d).unwrap().1["message"], "");
        d["message"] = "audio file".into();
        d["message_type"] = "audio".into();
        assert_eq!(donation(&d).unwrap().1["recording"], true);
        assert_eq!(donation(&d).unwrap().1["message"], "");
        d["name"] = "other".into();
        assert!(donation(&d).is_none());
    }

    #[test]
    fn twitch_requires_enabled_subscription_in_current_session() {
        for kind in [
            "channel.follow",
            "channel.subscribe",
            "channel.subscription.message",
            "channel.raid",
        ] {
            let mut response = json!({"data":[{"type":kind,"status":"enabled","transport":{"method":"websocket","session_id":"abc"}}]});
            assert!(confirmed_twitch(&response, kind, "abc"));
            assert!(!confirmed_twitch(&response, kind, "old"));
            response["data"][0]["status"] = "authorization_revoked".into();
            assert!(!confirmed_twitch(&response, kind, "abc"));
        }
        assert!(!confirmed_twitch(
            &json!({"data":[]}),
            "channel.follow",
            "abc"
        ));
    }

    #[test]
    fn twitch_history_is_private_and_imports_do_not_replay() {
        use crate::hub::Kind;
        let hub = SharedHub::default();
        let (_, overlay) = hub.add(Kind::Avatar);
        let mut history = history::History::new(Provider::Twitch);
        let mut row =
            json!({"user_id":"51","user_name":"Катя","followed_at":"2026-01-03T15:40:00Z"});
        let archive = json!({"total":1,"data":[row]});
        history.followers(followers(&archive).unwrap(), &hub);
        assert!(overlay.try_recv().is_err());
        assert!(hub.add(Kind::Preview).1.try_recv().is_err());
        assert!(
            hub.add(Kind::Settings)
                .1
                .try_recv()
                .unwrap()
                .contains("Катя")
        );
        row["followed_at"] = "2026-01-03T15:40:00.100Z".into();
        let msg = json!({"metadata":{"message_id":"abc","subscription_type":"channel.follow"},"payload":{"event":row}});
        let (id, alert) = twitch_event(&msg).unwrap();
        history.live(id.clone(), alert.clone(), &hub);
        history.live(id.clone(), alert, &hub);
        history.followers(followers(&archive).unwrap(), &hub);
        assert_eq!(overlay.try_iter().count(), 1);
        assert_eq!(
            hub.last("twitchHistory").unwrap()["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(history.replay(&id, &hub));
        let replay: Value = serde_json::from_str(&overlay.try_recv().unwrap()).unwrap();
        assert_eq!(replay["kind"], "follow");
        assert_eq!(replay["service"], "twitch");
        assert!(replay.get("imported").is_none());
        assert!(hub.last("donations").is_none());
        assert!(hub.add(Kind::Avatar).1.try_recv().is_err());
        history.clear(&hub);
        assert!(!history.replay(&id, &hub));
        assert!(followers(&json!({"total":20,"data":[]})).is_err());
    }

    #[test]
    fn twitch_notification_types() {
        for (subscription, kind) in [
            ("channel.follow", "follow"),
            ("channel.subscribe", "sub"),
            ("channel.subscription.message", "resub"),
            ("channel.raid", "raid"),
        ] {
            let notification = json!({"metadata":{"message_id":"abc","subscription_type":subscription},
                "payload":{"event":{"user_name":"Кот","from_broadcaster_user_name":"Рыба","viewers":25}}});
            let (id, alert) = twitch_event(&notification).unwrap();
            assert_eq!(id, "abc");
            assert_eq!(alert["kind"], kind);
            assert_eq!(alert["name"], if kind == "raid" { "Рыба" } else { "Кот" });
        }
        assert!(twitch_event(&json!({})).is_none());
    }

    #[test]
    fn partial_connection_returns_warning_to_its_own_tab() {
        let hub = SharedHub::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut s = Session {
            provider: Provider::Twitch,
            hub: hub.clone(),
            auth: Credentials {
                client: String::new(),
                token: String::new(),
            },
            active: Arc::new(Mutex::new(true)),
            save: false,
            journal: Journal::default(),
            history_at: None,
            requested_at: None,
            history_ok: false,
            reply: Some(tx),
            http: ureq::AgentBuilder::new().build(),
        };
        s.connected("Недоступны подписки", false);
        assert_eq!(rx.recv().unwrap()["ok"], false);
        assert_eq!(hub.last("twitch").unwrap()["ok"], false);
        s.connected("Twitch подключён", true);
        assert_eq!(hub.last("twitch").unwrap()["ok"], true);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn no_duplicate_late_or_replayed_events() {
        let hub = SharedHub::default();
        let (_, rx) = hub.add(crate::hub::Kind::Avatar);
        let s = Session {
            provider: Provider::Twitch,
            hub: hub.clone(),
            auth: Credentials {
                client: String::new(),
                token: String::new(),
            },
            active: Arc::new(Mutex::new(true)),
            save: false,
            journal: Journal::default(),
            history_at: None,
            requested_at: None,
            history_ok: false,
            reply: None,
            http: ureq::AgentBuilder::new().build(),
        };
        for _ in 0..2 {
            s.emit("1".into(), json!({"t":"alert"}));
        }
        *s.active.lock().unwrap() = false;
        s.emit("2".into(), json!({"t":"alert"}));
        assert_eq!(rx.try_iter().count(), 1);
        assert!(hub.add(crate::hub::Kind::Avatar).1.try_recv().is_err());
    }
}
