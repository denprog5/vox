//! Кэш привязан к сохранённому входу сервиса. Архив и первый снимок не выходят в эфир.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::path::PathBuf;

pub(super) type Journal = Arc<Mutex<History>>;
type Rows = VecDeque<(String, Value)>;
const LIMIT: usize = 240;
const WIDGET: &str = "ссылка оповещений";

pub(super) fn cache_path(provider: Provider) -> PathBuf {
    config::app_dir().join(match provider {
        Provider::Da => "donations.dpapi",
        Provider::Twitch => "twitch-events.dpapi",
    })
}

struct Cache {
    path: PathBuf,
    owner: [u8; 32],
}

impl Cache {
    fn load(&self) -> Option<Rows> {
        let bytes = protect(&std::fs::read(&self.path).ok()?, false)?;
        let (owner, rows): ([u8; 32], Rows) = serde_json::from_slice(&bytes).ok()?;
        (owner == self.owner
            && rows.len() <= LIMIT
            && rows
                .iter()
                .all(|(_, event)| event.is_object() && event["t"] == "alert"))
        .then_some(rows)
    }

    fn save(&self, rows: &Rows) -> Option<()> {
        let bytes = serde_json::to_vec(&(&self.owner, rows)).ok()?;
        counter::write_atomic(&self.path, &protect(&bytes, true)?).ok()
    }
}

#[derive(Default)]
pub(super) struct History {
    provider: Provider,
    rows: Rows,
    seen: VecDeque<String>,
    initial_id: Option<u64>,
    /// Последний донат, известный ещё до этого запуска.
    cached_id: u64,
    opened: Option<Instant>,
    /// Время сервера в момент подключения. Донаты позже него — новые, даже если
    /// историю удалось получить не сразу.
    since: Option<u64>,
    pub refresh: bool,
    pub older: bool,
    pub loading: bool,
    page: u64,
    last_page: u64,
    cache: Option<Cache>,
    unsaved: bool,
    note: String,
}

impl History {
    pub fn new(provider: Provider) -> Self {
        Self {
            provider,
            ..Self::default()
        }
    }

    pub fn open(&mut self, hub: &SharedHub, path: PathBuf, token: &str) {
        let cache = Cache {
            path,
            owner: Sha256::digest(token.as_bytes()).into(),
        };
        if let Some(rows) = cache.load() {
            self.cached_id = rows.iter().filter_map(|(id, _)| id.parse().ok()).max().unwrap_or(0);
            self.rows = rows;
            self.publish(hub);
        }
        self.opened = Some(Instant::now());
        self.cache = Some(cache);
    }

    pub fn server_time(&mut self, now: Option<u64>) {
        if let (None, Some(now), Some(opened)) = (self.since, now, self.opened) {
            self.since = Some(now.saturating_sub(opened.elapsed().as_secs()));
        }
    }

    fn is_fresh(&self, event: &Value) -> bool {
        self.since
            .is_some_and(|since| event["at"].as_u64().is_some_and(|at| at >= since))
    }

    pub fn clear(&mut self, hub: &SharedHub) {
        *self = Self::new(self.provider);
        self.publish(hub);
    }

    fn has_more(&self) -> bool {
        self.page > 0 && self.page < self.last_page && self.rows.len() < LIMIT
    }

    pub fn request_page(&mut self) -> u64 {
        if std::mem::take(&mut self.older) && self.has_more() {
            return self.page + 1;
        }
        1
    }

    fn publish(&self, hub: &SharedHub) {
        let key = if self.provider == Provider::Da {
            "donations"
        } else {
            "twitchHistory"
        };
        let items: Vec<_> = self
            .rows
            .iter()
            .map(|(id, event)| {
                if self.provider == Provider::Da {
                    json!({"id":id,"name":event["name"],"amount":event["amount"],"date":event["date"],"message":event["message"],"recording":event["recording"]})
                } else {
                    json!({"id":id,"name":event["name"],"kind":event["kind"],"date":event["date"],
                        "gift":event["gift"],"viewers":event["viewers"]})
                }
            })
            .collect();
        let note = if self.unsaved && self.note.is_empty() {
            "Не удалось сохранить историю на компьютере."
        } else {
            &self.note
        };
        hub.sticky(
            key,
            json!({"t":key,"items":items,"note":note,
            "more":self.has_more(),"limit":LIMIT})
            .to_string(),
        );
    }

    fn changed(&mut self, hub: &SharedHub) {
        if let Some(cache) = &self.cache {
            self.unsaved = cache.save(&self.rows).is_none();
        }
        self.publish(hub);
    }

    pub fn failed(&mut self, hub: &SharedHub, reason: &str) {
        self.note = reason.to_owned();
        self.publish(hub);
    }

    fn remember(
        &mut self,
        id: String,
        mut event: Value,
        show: bool,
        source: &str,
        hub: &SharedHub,
    ) -> bool {
        // Второй источник может дополнить неполное событие. Повторно его не показываем.
        if let Some((_, saved)) = self.rows.iter_mut().find(|(key, _)| key == &id) {
            let mut changed = false;
            // Helix может ответить быстрее, чем придёт живой фоллов из EventSub.
            if show
                && saved
                    .as_object_mut()
                    .and_then(|e| e.remove("imported"))
                    .is_some()
            {
                let overlays = hub.deliver(saved.clone());
                log(&format!("{id} · {source} · показ, оверлеев {overlays}"));
                changed = true;
            }
            if event["recording"] == true && saved["recording"] != true {
                saved["recording"] = true.into();
                saved["message"] = "".into();
                changed = true;
            }
            for key in ["name", "date", "message"] {
                if key == "message" && saved["recording"] == true {
                    continue;
                }
                if saved[key].as_str().unwrap_or("").is_empty()
                    && event[key].as_str().is_some_and(|s| !s.is_empty())
                {
                    saved[key] = event[key].take();
                    changed = true;
                }
            }
            return changed;
        }
        if self.seen.contains(&id) {
            return false;
        }
        event["service"] = self.provider.key().into();
        if self.provider == Provider::Da {
            event["donationId"] = id.clone().into();
        }
        if show {
            let overlays = hub.deliver(event.clone());
            log(&format!("{id} · {source} · показ, оверлеев {overlays}"));
        } else if source == WIDGET {
            log(&format!("{id} · {source} · только в историю"));
        }
        self.seen.push_back(id.clone());
        if self.seen.len() > 512 {
            self.seen.pop_front();
        }
        self.rows.push_front((id, event));
        true
    }

    pub fn live(&mut self, id: String, event: Value, hub: &SharedHub) {
        if self.remember(id, event, true, "прямой канал", hub) {
            self.rows.truncate(LIMIT);
            self.changed(hub);
        }
    }

    /// Донат из канала оповещений DA. Он приходит и тогда, когда вход или API не работают.
    /// Старый донат, который повторили в кабинете DA, попадает в историю, но не в эфир.
    pub fn widget(&mut self, id: String, event: Value, repeated: bool, hub: &SharedHub) {
        let number = id.parse::<u64>().unwrap_or_default();
        let new = match self.initial_id {
            Some(first) => number > first,
            None => number > self.cached_id && (!repeated || self.is_fresh(&event)),
        };
        if self.remember(id, event, new, WIDGET, hub) {
            self.sort_by_id();
            self.changed(hub);
        }
    }

    fn sort_by_id(&mut self) {
        self.rows
            .make_contiguous()
            .sort_by_key(|(id, _)| std::cmp::Reverse(id.parse::<u64>().unwrap_or_default()));
        self.rows.truncate(LIMIT);
    }

    pub fn followers(&mut self, batch: Vec<(String, Value)>, hub: &SharedHub) {
        let mut changed = false;
        for (id, mut event) in batch {
            event["imported"] = true.into();
            changed |= self.remember(id, event, false, "импорт", hub);
        }
        self.note.clear();
        if changed {
            self.rows
                .make_contiguous()
                .sort_by(|(_, a), (_, b)| b["date"].as_str().cmp(&a["date"].as_str()));
            self.rows.truncate(LIMIT);
            self.changed(hub);
        } else {
            self.publish(hub);
        }
    }

    pub fn sync(
        &mut self,
        mut batch: Vec<(String, Value)>,
        page: u64,
        meta: &Value,
        hub: &SharedHub,
    ) {
        let had_more = self.has_more();
        self.page = self.page.max(page);
        self.last_page = meta["last_page"].as_u64().unwrap_or(1);
        batch.sort_by_key(|(id, _)| id.parse::<u64>().unwrap_or_default());
        let first = self.initial_id.is_none();
        let initial = *self.initial_id.get_or_insert_with(|| {
            batch
                .iter()
                .filter_map(|(id, _)| id.parse::<u64>().ok())
                .max()
                .unwrap_or_default()
        });
        let mut changed = false;
        for (id, event) in batch {
            let number = id.parse::<u64>().unwrap_or_default();
            // Первый снимок не выводим, кроме донатов, пришедших уже после подключения.
            let new = page == 1
                && if first {
                    number > self.cached_id && self.is_fresh(&event)
                } else {
                    number > initial
                };
            changed |= self.remember(id, event, new, "история", hub);
        }
        let notify = self.refresh
            || first
            || page > 1
            || had_more != self.has_more()
            || !self.note.is_empty();
        if page == 1 {
            self.refresh = false;
        }
        self.note.clear();
        if changed {
            self.sort_by_id();
            self.changed(hub);
        } else if self.unsaved {
            self.changed(hub);
        } else if notify {
            self.publish(hub);
        }
    }

    pub fn replay(&self, id: &str, hub: &SharedHub) -> bool {
        self.replay_with(id, hub, false)
    }

    pub fn replay_with(&self, id: &str, hub: &SharedHub, cat_only: bool) -> bool {
        let Some((_, event)) = self.rows.iter().find(|(key, _)| key == id) else {
            return false;
        };
        let mut alert = event.clone();
        if self.provider == Provider::Da {
            alert["donationId"] = if cat_only { Value::Null } else { id.into() };
        }
        if let Some(fields) = alert.as_object_mut() {
            fields.remove("imported");
        }
        hub.alert(alert);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Kind;
    fn donation(id: u64) -> (String, Value) {
        (
            id.to_string(),
            json!({"t":"alert","kind":"donation","name":"Кот","amount":format!("{id} RUB"),"message":"private"}),
        )
    }

    #[test]
    fn history_recovers_gaps_and_only_manual_replays_repeat() {
        let hub = SharedHub::default();
        let (_, rx) = hub.add(Kind::Avatar);
        let mut history = History::default();
        history.sync(vec![donation(102), donation(101)], 1, &Value::Null, &hub);
        assert!(rx.try_recv().is_err());
        let (id, event) = donation(104);
        history.live(id, event, &hub);
        assert!(rx.recv().unwrap().contains("104 RUB"));
        history.sync(
            vec![donation(104), donation(103), donation(102)],
            1,
            &Value::Null,
            &hub,
        );
        assert!(rx.recv().unwrap().contains("103 RUB"));
        let (id, event) = donation(103);
        history.live(id, event, &hub);
        assert!(rx.try_recv().is_err());
        for _ in 0..2 {
            assert!(history.replay("101", &hub));
            let message = rx.recv().unwrap();
            assert!(message.contains("101 RUB") && !message.contains("private"));
        }
        assert!(!history.replay("999", &hub));
        assert_eq!(history.rows.len(), 4);
        assert!(hub.add(Kind::Preview).1.try_recv().is_err());
        assert_eq!(
            hub.last("donations").unwrap()["items"][0]["message"],
            "private"
        );
        assert!(
            hub.add(Kind::Settings)
                .1
                .try_recv()
                .unwrap()
                .contains("private")
        );
        assert!(hub.add(Kind::Avatar).1.try_recv().is_err());
        history.clear(&hub);
        assert!(!history.replay("101", &hub));
        assert!(
            hub.last("donations").unwrap()["items"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn widget_shows_new_donations_without_api_and_never_twice() {
        let hub = SharedHub::default();
        let (_, rx) = hub.add(Kind::Avatar);
        let mut history = History { cached_id: 100, ..History::default() };
        let send = |history: &mut History, id, repeated| {
            let (id, event) = donation(id);
            history.widget(id, event, repeated, &hub);
            rx.try_iter().count()
        };
        // API недоступен: новый донат в эфир, старый повтор из кабинета DA — нет.
        assert_eq!(send(&mut history, 105, false), 1);
        assert_eq!(send(&mut history, 105, false), 0);
        assert_eq!(send(&mut history, 104, true), 0);
        assert_eq!(send(&mut history, 99, false), 0);
        // API вернулся: тот же донат из истории и прямого канала не повторяем.
        history.sync(vec![donation(105), donation(99)], 1, &Value::Null, &hub);
        let (id, event) = donation(105);
        history.live(id, event, &hub);
        assert_eq!(send(&mut history, 98, false), 0);
        assert_eq!(send(&mut history, 106, true), 1);
        history.sync(vec![donation(106), donation(105)], 1, &Value::Null, &hub);
        assert_eq!(send(&mut history, 106, false), 0);
        let ids: Vec<_> = history.rows.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["106", "105", "104", "99", "98"]);
    }

    #[test]
    fn first_snapshot_shows_only_donations_made_after_connecting() {
        let hub = SharedHub::default();
        let (_, rx) = hub.add(Kind::Avatar);
        let mut history = History {
            opened: Some(Instant::now()),
            ..History::default()
        };
        history.server_time(None);
        history.server_time(Some(5000));
        history.server_time(Some(9000));
        assert_eq!(history.since, Some(5000));
        let at = |id, at: u64| {
            let (id, mut event) = donation(id);
            event["at"] = at.into();
            (id, event)
        };
        history.sync(vec![at(12, 5003), at(11, 4999), donation(10)], 1, &Value::Null, &hub);
        assert!(rx.try_recv().unwrap().contains("12 RUB"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn encrypted_history_and_late_message_are_private_to_one_login() {
        let path = std::env::temp_dir().join(format!("vox-history-{}.dpapi", std::process::id()));
        let hub = SharedHub::default();
        let (_, overlay) = hub.add(Kind::Avatar);
        let mut history = History::default();
        history.open(&hub, path.clone(), "one");
        let (id, mut event) = donation(19);
        event["message"] = "".into();
        history.live(id, event, &hub);
        assert!(overlay.try_recv().unwrap().contains("19 RUB"));
        history.sync(vec![donation(19)], 1, &json!({"last_page":2}), &hub);
        assert_eq!(history.request_page(), 1);
        history.older = true;
        assert_eq!(history.request_page(), 2);
        history.sync(vec![donation(18)], 2, &json!({"last_page":2}), &hub);
        assert!(!history.has_more());
        assert!(!String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains("private"));
        history.clear(&hub);
        history.open(&hub, path.clone(), "two");
        assert!(history.rows.is_empty());
        history.clear(&hub);
        history.open(&hub, path.clone(), "one");
        assert_eq!(history.rows.len(), 2);
        assert!(overlay.try_recv().is_err());
        hub.sticky(
            "cfg",
            json!({"t":"cfg","cfg":{"donation_messages":true}}).to_string(),
        );
        assert!(overlay.try_recv().is_ok());
        assert!(history.replay("19", &hub));
        assert!(overlay.try_recv().unwrap().contains("private"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn no_replay_storm_on_first_fetch_or_after_errors() {
        let hub = SharedHub::default();
        let (_, rx) = hub.add(Kind::Avatar);
        let mut history = History::default();
        history.failed(&hub, "Сеть");
        history.sync((1..=290).map(donation).collect(), 1, &Value::Null, &hub);
        assert!(rx.try_recv().is_err());
        assert_eq!(history.rows.len(), LIMIT);
        history.failed(&hub, "Сеть");
        history.sync(vec![donation(292), donation(291)], 1, &Value::Null, &hub);
        assert!(rx.recv().unwrap().contains("291 RUB"));
        assert!(rx.recv().unwrap().contains("292 RUB"));
        assert!(rx.try_recv().is_err());
    }
}
