//! Последние донаты хранятся только в памяти текущего входа.
//! Снимок при входе заполняет список, но не выводит старые донаты на стрим.
use super::*;
use std::collections::VecDeque;

pub(super) type Journal = Arc<Mutex<History>>;

#[derive(Default)]
pub(super) struct History {
    rows: VecDeque<(String, Value)>,
    seen: VecDeque<String>,
    // После первого снимка опоздавшие донаты могут иметь ID меньше уже полученного.
    initial_id: Option<u64>,
    pub refresh: bool,
    note: String,
}

impl History {
    pub fn clear(&mut self, hub: &SharedHub) {
        *self = Self::default();
        self.publish(hub);
    }

    fn publish(&self, hub: &SharedHub) {
        let items: Vec<_> = self
            .rows
            .iter()
            .map(|(id, event)| {
                json!({
                    "id":id, "name":event["name"], "amount":event["amount"], "date":event["date"],
                })
            })
            .collect();
        hub.sticky(
            "donations",
            json!({"t":"donations","items":items,"note":self.note}).to_string(),
        );
    }

    pub fn failed(&mut self, hub: &SharedHub, reason: &str) {
        self.note = reason.to_owned();
        self.publish(hub);
    }

    fn remember(&mut self, id: String, mut event: Value, show: bool, hub: &SharedHub) {
        if self.seen.contains(&id) {
            return;
        }
        event["service"] = "da".into();
        if show {
            hub.alert(event.clone());
        }
        self.seen.push_back(id.clone());
        if self.seen.len() > 512 {
            self.seen.pop_front();
        }
        self.rows.push_front((id, event));
        self.rows.truncate(50);
    }

    pub fn live(&mut self, id: String, event: Value, hub: &SharedHub) {
        self.remember(id, event, true, hub);
        self.publish(hub);
    }

    pub fn sync(&mut self, mut batch: Vec<(String, Value)>, hub: &SharedHub) {
        batch.sort_by_key(|(id, _)| id.parse::<u64>().unwrap_or_default());
        let first = self.initial_id.is_none();
        let initial = *self.initial_id.get_or_insert_with(|| {
            batch
                .iter()
                .filter_map(|(id, _)| id.parse::<u64>().ok())
                .max()
                .unwrap_or_default()
        });
        for (id, event) in batch {
            let new = !first && id.parse::<u64>().is_ok_and(|number| number > initial);
            if first || new || id.parse::<u64>().is_err() {
                self.remember(id, event, new, hub);
            }
        }
        self.rows
            .make_contiguous()
            .sort_by_key(|(id, _)| std::cmp::Reverse(id.parse::<u64>().unwrap_or_default()));
        self.note.clear();
        self.publish(hub);
    }

    pub fn replay(&self, id: &str, hub: &SharedHub) -> bool {
        let Some((_, event)) = self.rows.iter().find(|(key, _)| key == id) else {
            return false;
        };
        // Только явная команда владельца. Сумма и имя всегда из API.
        hub.alert(event.clone());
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
        history.sync(vec![donation(102), donation(101)], &hub);
        assert!(rx.try_recv().is_err());
        let (id, event) = donation(104);
        history.live(id, event, &hub);
        assert!(rx.recv().unwrap().contains("104 RUB"));
        history.sync(vec![donation(104), donation(103), donation(102)], &hub);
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
        assert!(
            !hub.last("donations")
                .unwrap()
                .to_string()
                .contains("private")
        );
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
    fn no_replay_storm_on_first_fetch_or_after_errors() {
        let hub = SharedHub::default();
        let (_, rx) = hub.add(Kind::Avatar);
        let mut history = History::default();
        history.failed(&hub, "Сеть");
        history.sync((1..=90).map(donation).collect(), &hub);
        assert!(rx.try_recv().is_err());
        assert_eq!(history.rows.len(), 50);
        history.failed(&hub, "Сеть");
        history.sync(vec![donation(92), donation(91)], &hub);
        assert!(rx.recv().unwrap().contains("91 RUB"));
        assert!(rx.recv().unwrap().contains("92 RUB"));
        assert!(rx.try_recv().is_err());
    }
}
