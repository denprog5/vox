//! Обновления с GitHub Releases. Поток почти всё время спит: проверка через 15 с после запуска
//! и потом раз в 6 часов — один HTTPS-запрос через системный WinHTTP (без своих TLS-библиотек).
//!
//! При включённом автообновлении устанавливаем новые версии, пока OBS закрыт.
//! Если сеть недоступна или OBS открыт, повторяем проверку через пять минут.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{self, Thread};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};
use windows_sys::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts,
};

use crate::config::exe_dir;
use crate::hub::SharedHub;
use crate::win;

pub const REPO: &str = "denprog5/vox";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const FIRST_CHECK: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_secs(5 * 60);
const INTERVAL: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// Установщик: облегчённый (без модели), если программа уже установлена.
    asset_url: Option<String>,
    sha256: Option<String>,
}

/// Версия найденного обновления (для меню трея).
static FOUND: Mutex<Option<String>> = Mutex::new(None);

pub fn found() -> Option<String> {
    FOUND.lock().unwrap().clone()
}

#[derive(Default)]
struct Shared {
    /// Пользователь нажал «Проверить обновления».
    manual: bool,
    /// Пользователь согласился поставить уже найденное обновление.
    install: bool,
    auto: bool,
}

pub struct Updater {
    shared: Arc<Mutex<Shared>>,
    thread: Thread,
}

impl Updater {
    pub fn spawn(auto: bool, hub: SharedHub) -> Updater {
        let shared = Arc::new(Mutex::new(Shared {
            auto,
            ..Default::default()
        }));
        let s = shared.clone();
        let handle = thread::Builder::new()
            .name("update".into())
            .spawn(move || run(s, hub))
            .expect("spawn update");
        Updater {
            shared,
            thread: handle.thread().clone(),
        }
    }

    pub fn set_auto(&self, auto: bool) {
        let mut state = self.shared.lock().unwrap();
        if auto && !state.auto {
            self.thread.unpark();
        }
        state.auto = auto;
    }

    pub fn check_now(&self) {
        self.shared.lock().unwrap().manual = true;
        self.thread.unpark();
    }

    pub fn install_found(&self) {
        self.shared.lock().unwrap().install = true;
        self.thread.unpark();
    }
}

/// Программа поставлена установщиком (рядом лежит деинсталлятор Inno Setup) —
/// значит, обновление можно поставить тихо поверх.
pub fn installed() -> bool {
    exe_dir().join("unins000.exe").exists()
}

fn run(shared: Arc<Mutex<Shared>>, hub: SharedHub) {
    win::lower_current_thread();
    publish(&hub, None, None);
    let mut found: Option<Release> = None;
    let mut delay = FIRST_CHECK;
    let mut cleaned = !installed();
    loop {
        thread::park_timeout(delay);
        // К первой проверке установщик, который нас запустил, уже закрылся.
        if !std::mem::replace(&mut cleaned, true) {
            remove_old_installers(&std::env::temp_dir());
        }
        let (manual, install, auto) = {
            let mut s = shared.lock().unwrap();
            let r = (s.manual, s.install, s.auto);
            s.manual = false;
            s.install = false;
            r
        };
        delay = INTERVAL;
        let explicit = manual || install;
        if !install || found.is_none() {
            if manual {
                publish(&hub, None, Some("проверяю…"));
            }
            match latest() {
                Ok(release) => {
                    found = release;
                    *FOUND.lock().unwrap() = found.as_ref().map(|r| r.version.clone());
                    win::notify_main(win::EV_REFRESH);
                }
                Err(e) => {
                    publish(&hub, found.as_ref().map(|r| r.version.as_str()), Some("не удалось проверить"));
                    if explicit {
                        win::error_box(&format!("Не удалось проверить обновления:\n{e}"));
                    }
                    if auto && installed() {
                        delay = RETRY;
                    }
                    continue;
                }
            }
        }
        let Some(rel) = found.as_ref() else {
            publish(&hub, None, Some("это последняя версия"));
            if explicit {
                win::info_box(&format!("У вас последняя версия — {VERSION}."));
            }
            continue;
        };
        let report = |note| publish(&hub, Some(&rel.version), note);
        report(None);
        if manual && !win::ask_yes_no(&format!(
            "Вышла версия {} (у вас {VERSION}). Установить сейчас?\n\n\
             Vox перезапустится, настройки и счёт сохранятся.",
            rel.version
        )) {
            continue;
        }
        if !installed() {
            if explicit {
                win::shell_open(&rel.page);
            }
            continue;
        }
        if !explicit && !auto {
            continue;
        }
        // Не загружаем пакет во время стрима. Проверяем ещё раз после
        // скачивания: за это время OBS мог открыться, а настройка измениться.
        let can_install = || {
            if explicit {
                return true;
            }
            if !shared.lock().unwrap().auto {
                report(None);
                return false;
            }
            if win::obs_running() {
                report(Some("после закрытия OBS"));
                return false;
            }
            true
        };
        if !can_install() {
            delay = RETRY;
            continue;
        }
        report(Some("скачиваю…"));
        let result = download(rel).and_then(|setup| {
            if !can_install() {
                let _ = std::fs::remove_file(setup);
                return Ok(false);
            }
            report(Some("устанавливаю…"));
            launch_installer(&setup).map(|_| true)
        });
        match result {
            Ok(true) => {
                win::notify_main(win::EV_QUIT);
                return;
            }
            Ok(false) => delay = RETRY,
            Err(e) => {
                report(Some("не удалось обновить"));
                if explicit {
                    win::error_box(&format!("Не удалось обновить Vox:\n{e}"));
                }
                if auto {
                    delay = RETRY;
                }
            }
        }
    }
}

/// Состояние для страницы настроек: версия, найденное обновление, итог последней проверки.
fn publish(hub: &SharedHub, found: Option<&str>, note: Option<&str>) {
    let msg = serde_json::json!({
        "t": "update",
        "version": VERSION,
        "found": found,
        "note": note,
    });
    hub.sticky("update", msg.to_string());
}

/// Установщик пишет маркер только в PrepareToInstall, когда проверена папка
/// и можно заменять файлы. Если он не запустился или отказался от обновления,
/// работающее приложение остаётся в трее.
fn launch_installer(setup: &std::path::Path) -> Result<(), String> {
    let dir = exe_dir();
    let marker = setup.with_extension("exe.ready");
    let mut child = std::process::Command::new(setup)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/RELAUNCH=1", "/VOXWAIT=1"])
        .arg(format!("/DIR={}", dir.display()))
        .arg(format!("/VOXDIR={}", dir.display()))
        .spawn()
        .map_err(|e| {
            let _ = std::fs::remove_file(setup);
            e.to_string()
        })?;
    loop {
        if marker.is_file() {
            let _ = std::fs::remove_file(marker);
            return Ok(());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            let _ = std::fs::remove_file(setup);
            return Err(format!("Установщик завершился до замены файлов ({status})."));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Скачанный установщик после обновления больше не нужен. Занятый файл удалим в другой раз.
fn remove_old_installers(dir: &std::path::Path) {
    let ours = |name: &str| {
        name.strip_prefix("Vox-")
            .and_then(|s| s.strip_suffix(".exe"))
            .and_then(|s| s.split_once('-'))
            .is_some_and(|(pid, stamp)| {
                [pid, stamp]
                    .iter()
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
    };
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(ours) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn download(rel: &Release) -> Result<PathBuf, String> {
    use std::io::Write;
    let url = rel.asset_url.as_deref().ok_or("нет установщика")?;
    let want = rel.sha256.as_deref().ok_or("нет контрольной суммы")?;
    let data = http_get(url)?;
    verify_digest(&data, want)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?.as_nanos();
    let path = std::env::temp_dir().join(format!("Vox-{}-{stamp}.exe", std::process::id()));
    std::fs::File::create_new(&path).and_then(|mut file| file.write_all(&data))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

fn verify_digest(data: &[u8], want: &str) -> Result<(), String> {
    let got = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect::<String>();
    if !got.eq_ignore_ascii_case(want) {
        return Err("контрольная сумма файла не совпала".into());
    }
    Ok(())
}

fn models_ready(dir: &std::path::Path) -> bool {
    [
        "ced-small/model.int8.onnx", "ced-small/class_labels_indices.csv",
        "zipformer-ru/encoder.int8.onnx", "zipformer-ru/decoder.onnx",
        "zipformer-ru/joiner.int8.onnx", "zipformer-ru/tokens.txt",
    ].iter().all(|file| dir.join(file).metadata().is_ok_and(|m| m.is_file() && m.len() > 0))
}

/// `Ok(None)` — новее нет.
fn latest() -> Result<Option<Release>, String> {
    let body = http_get(&format!(
        "https://api.github.com/repos/{REPO}/releases/latest"
    ))?;
    let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let release = parse_release(&v, installed(), models_ready(&exe_dir().join("models")))
        .ok_or("некорректный ответ GitHub")?;
    Ok(is_newer(&release.version, VERSION).then_some(release))
}

fn parse_release(v: &Value, installed: bool, models: bool) -> Option<Release> {
    let tag = v["tag_name"].as_str()?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let pick = |kind: &str| {
        let name = format!("Vox-{kind}-{version}.exe");
        let url = format!("https://github.com/{REPO}/releases/download/{tag}/{name}");
        let a = v["assets"].as_array()?.iter().find(|a| a["name"] == name && a["browser_download_url"] == url)?;
        let digest = a["digest"].as_str()?.strip_prefix("sha256:")?;
        (digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| (url, digest.to_owned()))
    };
    let asset = if installed && models {
        pick("Update").or_else(|| pick("Setup"))
    } else if installed {
        pick("Setup")
    } else {
        None
    };
    let (asset_url, sha256) = asset.unzip();
    Some(Release {
        page: format!("https://github.com/{REPO}/releases/tag/{tag}"),
        asset_url,
        sha256,
        version: version.to_string(),
    })
}

fn is_newer(candidate: &str, current: &str) -> bool {
    let parse =
        |s: &str| -> Vec<u64> { s.split(['.', '-']).map_while(|p| p.parse().ok()).collect() };
    parse(candidate) > parse(current)
}

struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// GET по HTTPS через WinHTTP: системные прокси, сертификаты и редиректы (GitHub отдаёт файлы
/// релиза через редирект на свой CDN).
fn http_get(url: &str) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("нужен https")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = if path.is_empty() { "/" } else { path };
    let err = |what: &str| format!("{what}: ошибка {}", std::io::Error::last_os_error());

    let agent = win::wide(format!("Vox/{VERSION}"));
    let session = Handle(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err(err("WinHttpOpen"));
    }
    unsafe { WinHttpSetTimeouts(session.0, 10_000, 10_000, 30_000, 30_000) };
    let host_w = win::wide(host);
    let conn = Handle(unsafe {
        WinHttpConnect(session.0, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0)
    });
    if conn.0.is_null() {
        return Err(err("подключение"));
    }
    let verb = win::wide("GET");
    let path_w = win::wide(path);
    let req = Handle(unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if req.0.is_null() {
        return Err(err("запрос"));
    }
    let headers = win::wide("Accept: application/vnd.github+json, application/octet-stream");
    let ok = unsafe {
        WinHttpSendRequest(
            req.0,
            headers.as_ptr(),
            u32::MAX, // строка заканчивается нулём
            std::ptr::null(),
            0,
            0,
            0,
        ) != 0
            && WinHttpReceiveResponse(req.0, std::ptr::null_mut()) != 0
    };
    if !ok {
        return Err(err("нет связи с GitHub"));
    }
    let mut code = 0u32;
    let mut size = 4u32;
    unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut code as *mut u32).cast(),
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if code != 200 {
        return Err(format!("GitHub ответил {code}"));
    }
    let mut body = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        if unsafe { WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read) }
            == 0
        {
            return Err(err("чтение ответа"));
        }
        if read == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&buf[..read as usize]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_own_downloaded_installers_are_removed() {
        let dir = std::env::temp_dir().join(format!("vox-clean-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let keep = ["Vox-Setup-2.8.1.exe", "Vox-1-2.txt", "Vox-1-.exe", "Other-1-2.exe"];
        for name in keep.iter().chain(&["Vox-1300-1797710769450764800.exe"]) {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        remove_old_installers(&dir);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), keep.len());
        assert!(keep.iter().all(|name| dir.join(name).exists()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn update_versions_compare() {
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("1.10.0", "1.9.3"));
        assert!(is_newer("2.0.0", "1.99.99"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
    }

    #[test]
    fn update_picks_verified_package_for_installed_models() {
        let asset = |kind: &str| {
            let name = format!("Vox-{kind}-2.3.1.exe");
            json!({ "name": name, "digest": format!("sha256:{}", "a".repeat(64)),
                "browser_download_url": format!("https://github.com/{REPO}/releases/download/v2.3.1/{name}") })
        };
        let mut v = json!({"tag_name":"v2.3.1","assets":[asset("Setup"), asset("Update")]});
        let url = |v: &Value, installed, models| parse_release(v, installed, models).unwrap().asset_url;
        assert!(url(&v, true, true).unwrap().ends_with("Vox-Update-2.3.1.exe"));
        assert!(url(&v, true, false).unwrap().ends_with("Vox-Setup-2.3.1.exe"));
        assert!(url(&v, false, true).is_none());
        v["assets"][1]["digest"] = Value::Null;
        assert!(url(&v, true, true).unwrap().ends_with("Vox-Setup-2.3.1.exe"));
        v["assets"][0]["browser_download_url"] = json!("https://example.com/setup.exe");
        assert!(url(&v, true, true).is_none());
    }

    #[test]
    fn rejects_changed_download() {
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_digest(b"abc", hash).is_ok());
        assert!(verify_digest(b"abcd", hash).is_err());
    }

    #[test]
    #[ignore = "Проверка опубликованной версии через WinHTTP без запуска установщика"]
    fn check_public_update() {
        let body = http_get(&format!("https://api.github.com/repos/{REPO}/releases/latest")).unwrap();
        let data = serde_json::from_slice(&body).unwrap();
        let rel = parse_release(&data, true, true).unwrap();
        assert_eq!(rel.version, VERSION);
        assert!(rel.asset_url.as_deref().unwrap().contains("/Vox-Update-"));
        let setup = download(&rel).unwrap();
        println!("{}: {} bytes, SHA-256 OK", rel.version, setup.metadata().unwrap().len());
        std::fs::remove_file(setup).unwrap();
    }
}
