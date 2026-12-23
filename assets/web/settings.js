(() => {
  const $ = (s) => document.querySelector(s);
  const all = (s) => [...document.querySelectorAll(s)];
  const icons = {
    eye: "M2 12Q12-4 22 12 12 28 2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z",
    game: "M6 6h12q2 0 3 4l1 7q-1 4-4 1l-2-3H8l-2 3q-3 3-4-1l1-7q1-4 3-4ZM6 11h4m-2-2v4m8-3h.1m2 2h.1",
    mic: "M9 5a3 3 0 0 1 6 0v7a3 3 0 0 1-6 0ZM5 10v2a7 7 0 0 0 14 0v-2m-7 9v3m-3 0h6",
    smile: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0ZM8 14q4 5 8 0M9 9h.1M15 9h.1",
    screen: "M4 3h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V5q0-2 2-2ZM12 17v4m-5 0h10",
    wave: "M2 10v4m4-8v12m4-16v20m4-14v8m4-11v14m4-9v4",
    gift: "M3 8h18v4H3ZM5 12v9h14v-9m-7 9V8C0 8 8-4 12 8c4-12 12 0 0 0Z",
    hash: "M10 3 6 21M18 3l-4 18M4 9h17M3 15h17",
    settings: "M10 2h4l.7 2.8 2.1 1.1 2.7-.7 2.1 3.6-2 2V13l2 2.2-2.1 3.6-2.7-.8-2.1 1.2L14 22h-4l-.7-2.8L7.2 18l-2.7.8-2.1-3.6 2-2.2v-2.2l-2-2 2.1-3.6 2.7.7 2.1-1.1ZM15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0Z",
    heart: "M12 21 3 12C-3 5 7-1 12 6c5-7 15-1 9 6Z",
    chat: "M3 4h18v13H11l-5 4v-4H3ZM9 8v5m6-5v5",
    search: "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0Zm-2 5 6 6",
    back: "M15 5l-7 7 7 7", next: "M9 5l7 7-7 7",
    refresh: "M20 5v6h-6m6 0a8 8 0 1 0-1.5 6",
    star: "M12 1Q13 11 23 12 13 13 12 23 11 13 1 12 11 11 12 1Z",
    spark: "M10 3q1 9 9 10-8 1-9 9-1-8-8-9 7-1 8-10ZM19 2v6m-3-3h6",
    mute: "M2 9h4l5-4v14l-5-4H2ZM16 10l5 5m0-5-5 5",
    loud: "M2 9h4l5-4v14l-5-4H2ZM15 8q4 4 0 8m3-11q7 7 0 14",
    play: "M6 4v16l13-8Z",
    sliders: "M2 7h3m5 0h12M2 17h12m5 0h3M10 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0ZM19 17a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0Z",
    text: "M4 6h16M4 12h16M4 18h10",
    info: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0ZM12 11v6m0-10h.1",
    copy: "M9 9h12v12H9ZM15 5V3H3v12h2",
    undo: "M9 4 3 10l6 6m-6-6h12a6 6 0 0 1 0 12",
    trash: "M3 6h18M9 6V3h6v3m-10 0 1 15h12l1-15M10 10v7m4-7v7",
  };
  const icon = (k) => `<svg aria-hidden="true" viewBox="0 0 24 24" fill="${k === 'star' ? 'currentColor' : 'none'}" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="${icons[k]}"/></svg>`;
  all("[data-icon]").forEach(el => el.innerHTML = icon(el.dataset.icon));

  const EMO = { laugh: "Смех", sad: "Грусть", surprise: "Удивление", sing: "Пение" };
  const TRAIN = { neutral: "Обычная речь", shout: "Крик", ...EMO };
  const ACTION = { ...EMO, eat: "Еда", none: "Сброс" };
  const CLS = Object.fromEntries(Object.entries(TRAIN).map(([k, t]) => [k, t.toLowerCase()]));
  const WORDS = ["laugh", "sad", "surprise"];
  const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
  const esc = s => String(s).replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  let preview = null, rec = null, training = null, ready = false, netShout = false, page, lastMeter;
  const recSec = (k) => k === "neutral" ? 8 : 4;
  const RU = { "Speech": "речь", "Male speech, man speaking": "мужская речь", "Female speech, woman speaking": "женская речь",
    "Laughter": "смех", "Giggle": "хихиканье", "Snicker": "хихиканье", "Belly laugh": "хохот", "Chuckle, chortle": "смешок",
    "Sigh": "вздох", "Crying, sobbing": "плач", "Whimper": "всхлип", "Groan": "стон", "Wail, moan": "стон", "Gasp": "«ах!»",
    "Singing": "пение", "Humming": "мычание", "Music": "музыка", "Breathing": "дыхание", "Shout": "крик", "Yell": "вопль",
    "Screaming": "визг", "Silence": "тишина", "Cough": "кашель", "Throat clearing": "откашливание", "Conversation": "разговор",
    "Narration, monologue": "рассказ", "Inside, small room": "комната", "Typing": "печать", "Computer keyboard": "клавиатура",
    "Child speech, kid speaking": "детская речь", "Whispering": "шёпот", "Sniff": "шмыганье", "Snort": "фырканье", "Burping, eructation": "отрыжка" };
  let cfg = null, ws = null, saveT = 0, calib = null, voice = "quiet", emo = "none";
  const pct = (v, lo = -75, hi = 0) => `${Math.max(0, Math.min(100, (v - lo) / (hi - lo) * 100))}%`;
  const send = (o) => ws && ws.readyState === 1 && ws.send(JSON.stringify(o));
  // Правки за 200 мс копятся в одну; вложенные ({ swears: {…} }) склеиваются, а не затирают друг друга.
  const deep = (dst, src) => { for (const [k, v] of Object.entries(src)) {
    if (v && typeof v === "object" && !Array.isArray(v)) deep(dst[k] && typeof dst[k] === "object" ? dst[k] : (dst[k] = {}), v); else dst[k] = v; } return dst; };
  let pending = {}, saveTimer;
  function flush() {
    clearTimeout(saveT);
    if (!Object.keys(pending).length || ws?.readyState !== 1) return;
    const v = pending;
    pending = {};
    send({ c: "set", v });
  }
  function set(patch) {
    deep(pending, patch);
    clearTimeout(saveT);
    clearTimeout(saveTimer);
    $("#save").textContent = "Сохранение…";
    saveT = setTimeout(flush, 200);
  }
  window.addEventListener("pagehide", flush);

  function navigate() {
    const section = all("main section").find(el => "#" + el.id === location.hash) || $("#s-voice");
    page = section.id;
    all("main section").forEach(el => el.hidden = el !== section);
    all("nav a").forEach(el => {
      if (el.hash === "#" + page) el.setAttribute("aria-current", "page");
      else el.removeAttribute("aria-current");
    });
    if (calib && page !== "s-voice") cancelCalibration();
    if (rec?.countdown && page !== "s-train") recEnd("Запись отменена");
    document.title = section.querySelector("h1").textContent + " · Vox";
    window.scrollTo(0, 0);
    if (lastMeter) meter(lastMeter);
  }
  window.addEventListener("hashchange", navigate);
  $("#toPreview").onclick = () => {
    $("aside").focus({ preventScroll: true });
    $("aside").scrollIntoView({ block: "start" });
  };

  $("#emos").innerHTML = Object.entries({ ...EMO, shout: "Крик" }).map(([k,t]) => `
    <div class="emo">
      <label class="line">${k === 'shout' ? icon('loud') : `<input type="checkbox" data-on="${k}">`}${t}</label>
      <div class="meter small" data-m="${k}"><i></i><b style="left:66.6%"></b></div>
      <div class="line"><input type="range" min="1" max="10" aria-label="Чувствительность · ${t}" ${k === "shout" ? 'id="shout_sens"' : `data-sens="${k}"`}>
        <span class="val" ${k === "shout" ? 'id="shout_sensV"' : `data-sv="${k}"`}></span></div>
    </div>`).join("");
  $("#words").innerHTML = WORDS.map(k => `<label for="dict-${k}">${EMO[k]}</label><input id="dict-${k}" type="text" data-words="${k}" spellcheck="false">`).join("");
  $("#trains").innerHTML = Object.entries(TRAIN).map(([k,t]) => `
    <div class="train">
      <div class="line"><span class="portrait ink" data-f="${k === "neutral" ? "idle" : k}"><img src="/img/${k === "neutral" ? "talk" : k}.webp" alt=""></span>
        <div>${t}<span class="num" data-cnt="${k}"></span><small data-acc="${k}"></small></div>
      </div>
      <button data-rec="${k}" aria-label="Записать · ${t}">${icon("mic")} Записать · ${recSec(k)} с</button>
      <div class="line"><button class="delete" data-last="${k}" title="Удалить последнюю запись" aria-label="Удалить последнюю · ${t}">${icon("undo")}</button>
      <button class="delete" data-del="${k}" title="Удалить все записи" aria-label="Удалить все · ${t}">${icon("trash")}</button></div>
    </div>`).join("");
  $("#keys").innerHTML = Object.values(ACTION).map((t, i) =>
    `<div class="line"><span>${t}</span><kbd>Ctrl + Alt + ${(i+1)%6}</kbd></div>`).join("");

  // Локальная примерка не меняет состояние OBS.
  $("#faces").innerHTML = Object.entries(ACTION).filter(([k]) => k !== "none").map(([k,t]) =>
    `<button data-face="${k}" title="${t}" aria-label="Примерить · ${t}" aria-pressed="false"><span class="ink" data-f="${k}"><img src="/img/${k === "eat" ? "eat-1" : k}.webp" alt=""></span></button>`).join("");
  function tryOn(k) {
    preview = k;
    all("[data-face]").forEach(b => b.setAttribute("aria-pressed", b.dataset.face === k));
    $("#showObs").disabled = !k || !cfg || ws?.readyState !== 1;
    $("#showObs").classList.toggle("primary", !!k);
    $("#clearTest").hidden = !k;
    $("#localCat").hidden = !k;
    $(".stage iframe").hidden = !!k;
    $("#testLabel").textContent = k ? ACTION[k] + " · примерка" : "Примерить эмоцию";
    $("#localCat").dataset.f = k || "idle";
    if (k) $("#localCat img").src = $('[data-face="' + k + '"] img').src;
    showEmotion();
  }
  function showEmotion() {
    $("#emoChip").hidden = !!preview || emo === "none";
    $("#emoChip").textContent = ACTION[emo] || "";
  }
  all("[data-face]").forEach(b => b.onclick = () => tryOn(preview === b.dataset.face ? null : b.dataset.face));
  $("#clearTest").onclick = () => tryOn(null);
  $("#showObs").onclick = () => { if (preview) send({ c: "emo", e: preview }); tryOn(null); };
  $("#resetObs").onclick = () => { send({ c: "emo", e: "none" }); tryOn(null); };
  $("#refresh").onclick = () => send({ c: "mics" });

  for (const [selector, field] of [["#sw_copy","#sw_file"], ["#copyUrl","#url"], ["#quickCopy","#url"]]) {
    const button = $(selector), label = button.querySelector("span") || button;
    const original = label.textContent;
    let timer;
    button.onclick = async () => {
      const value = $(field).value;
      if (!value) return;
      let ok = false;
      try { await navigator.clipboard.writeText(value); ok = true; }
      catch {
        const temp = document.createElement("textarea");
        temp.value = value;
        document.body.append(temp);
        temp.select();
        try { ok = document.execCommand("copy"); } finally { temp.remove(); }
      }
      label.textContent = ok ? "Скопировано ✓" : "Ошибка копирования";
      clearTimeout(timer);
      timer = setTimeout(() => label.textContent = original, 1600);
    };
  }
  // ---------- fill from config
  function showSkin() {
    document.body.classList.toggle("noir", cfg.noir);
    $("#localCat").classList.toggle("mirrored", !!cfg.mirror_cat);
    for (const select of all("[data-event]")) {
      select.querySelector('[value="heart"]').hidden = !cfg.noir;
      select.querySelector('[value="money"]').hidden = !cfg.noir;
      const kind = select.dataset.event;
      let action = cfg.event_reactions[kind];
      if (!cfg.noir && action === "money") action = "eat";
      if (!cfg.noir && action === "heart") action = kind === "follow" ? "surprise" : kind === "resub" ? "sing" : "laugh";
      select.value = action;
    }
    for (const b of all("[data-skin]")) {
      b.setAttribute("aria-pressed", (b.dataset.skin === "noir") === cfg.noir);
    }
  }
  all("[data-skin]").forEach(b => b.onclick = () => {
    cfg.noir = b.dataset.skin === "noir";
    showSkin();
    set({ noir: cfg.noir });
    flush();
  });
  function fill() {
    showSkin();
    for (const id of ["mic_gain_db", "talk_db", "shout_db", "eat_seconds", "bounce", "voice_volume", "voice_pitch"]) $("#" + id).value = cfg[id];
    for (const id of ["listening", "hotkeys", "breathing", "blink", "mirror_cat", "donation_messages", "donation_voice", "autostart", "auto_update"]) $("#" + id).checked = !!cfg[id];
    $("#shout_sens").value = cfg.shout_sens;
    for (const k in EMO) {
      document.querySelector(`[data-on=${k}]`).checked = cfg.emotions[k].on;
      const s = document.querySelector(`[data-sens=${k}]`); if (s) s.value = cfg.emotions[k].sens;
    }
    document.querySelectorAll("[data-words]").forEach((el) => {
      if (document.activeElement !== el) el.value = (cfg.words?.[el.dataset.words] || []).join(", ");
    });
    const sw = cfg.swears;
    $("#sw_on").checked = sw.on; $("#sw_mode").value = sw.reset_mode; $("#sw_hour").value = sw.day_start_hour;
    $("#sw_hour").hidden = sw.reset_mode !== "daily";
    const keep = (id, v) => { if (document.activeElement !== $(id)) $(id).value = v; };
    keep("#sw_file", sw.output_file); keep("#sw_template", sw.template);
    keep("#sw_extra", sw.extra_words.join(", ")); keep("#sw_ignore", sw.ignore_words.join(", "));
    labels();
    controls();
  }
  function labels() {
    $("#mic_gain_dbV").textContent = "+" + cfg.mic_gain_db + " дБ";
    $("#talk_dbV").textContent = cfg.talk_db + " дБ"; $("#shout_dbV").textContent = cfg.shout_db + " дБ";
    $("#eat_secondsV").textContent = cfg.eat_seconds + " с";
    $("#voice_volumeV").textContent = cfg.voice_volume + "%";
    $("#voice_pitchV").textContent = cfg.voice_pitch + "%";
    updateVoiceNote();
    sampleVoice.setVolume(cfg.voice_volume);
    $("#previewVoice").disabled = !cfg.voice_volume && !testingVoice;
    $("#bounceV").textContent = cfg.bounce + " px";
    $("#micMeter .t").style.left = pct(cfg.talk_db); $("#micMeter .s").style.left = pct(cfg.shout_db);
    for (const k in EMO) { const v = document.querySelector(`[data-sv=${k}]`); if (v) v.textContent = cfg.emotions[k].sens; }
    $("#talkMark").textContent = cfg.talk_db + " дБ";
    $("#shoutMark").textContent = cfg.shout_db + " дБ";
    $("#shout_sensV").textContent = cfg.shout_sens;
  }

  // ---------- inputs
  for (const id of ["mic_gain_db", "talk_db", "shout_db", "eat_seconds", "bounce", "voice_volume", "voice_pitch"]) {
    $("#" + id).addEventListener("input", (e) => {
      cfg[id] = +e.target.value;
      const patch = { [id]: cfg[id] };
      if (id === "talk_db" && cfg.shout_db < cfg.talk_db + 4) { cfg.shout_db = cfg.talk_db + 4; $("#shout_db").value = cfg.shout_db; patch.shout_db = cfg.shout_db; }
      labels(); set(patch);
    });
  }
  for (const id of ["listening", "hotkeys", "breathing", "blink", "mirror_cat", "donation_messages", "donation_voice", "autostart", "auto_update"]) {
    $("#" + id).addEventListener("change", (e) => { cfg[id] = e.target.checked; set({ [id]: cfg[id] }); controls(); });
  }
  document.querySelectorAll("[data-on]").forEach((el) => el.addEventListener("change", () => {
    const k = el.dataset.on; cfg.emotions[k].on = el.checked; set({ emotions: { [k]: { on: el.checked } } }); controls();
  }));
  document.querySelectorAll("[data-sens]").forEach((el) => el.addEventListener("input", () => {
    const k = el.dataset.sens; cfg.emotions[k].sens = +el.value; labels(); set({ emotions: { [k]: { sens: +el.value } } });
  }));
  document.querySelectorAll("[data-words]").forEach((el) => el.addEventListener("input", () => {
    const list = el.value.split(",").map((w) => w.trim()).filter(Boolean);
    cfg.words[el.dataset.words] = list; set({ words: { [el.dataset.words]: list } });
  }));
  // ---------- счётчик мата
  $("#sw_hour").innerHTML = Array.from({ length: 24 }, (_, h) => `<option value="${h}">с ${String(h).padStart(2, "0")}:00</option>`).join("");
  const swSet = (patch) => { Object.assign(cfg.swears, patch); set({ swears: patch }); };
  $("#sw_on").addEventListener("change", (e) => swSet({ on: e.target.checked }));
  $("#sw_mode").addEventListener("change", (e) => { swSet({ reset_mode: e.target.value }); $("#sw_hour").hidden = e.target.value !== "daily"; });
  $("#sw_hour").addEventListener("change", (e) => swSet({ day_start_hour: +e.target.value }));
  // Путь — по Enter или уходу с поля: иначе файлы создавались бы на каждой букве.
  $("#sw_file").addEventListener("change", (e) => { const v = e.target.value.trim(); if (v) swSet({ output_file: v }); else e.target.value = cfg.swears.output_file; });
  $("#sw_template").addEventListener("input", (e) => swSet({ template: e.target.value || "{count}" }));
  const wordList = (v) => v.split(",").map((w) => w.trim()).filter(Boolean);
  $("#sw_extra").addEventListener("input", (e) => swSet({ extra_words: wordList(e.target.value) }));
  $("#sw_ignore").addEventListener("input", (e) => swSet({ ignore_words: wordList(e.target.value) }));
  $("#sw_reset").addEventListener("click", () => { if (confirm("Обнулить счётчик мата?")) send({ c: "swears", a: "reset" }); });
  // ---------- обновления
  let updFound = null;
  $("#updBtn").addEventListener("click", () => send({ c: "update", a: updFound ? "install" : "check" }));
  function onUpdate(d) {
    updFound = d.found;
    $("#updInfo").textContent = `Версия ${d.version}` + (d.found ? ` → ${d.found}` : "") + (d.note ? ` · ${d.note}` : "");
    $("#updBtn").textContent = d.found ? `⬇ Установить ${d.found}` : "Проверить";
    $("#updBtn").classList.toggle("primary", !!d.found);
  }
  function onSwears(d) {
    $("#sw_count").textContent = d.count;
    const n = d.count % 100, k = n % 10;
    $("#sw_count").nextElementSibling.textContent = n > 10 && n < 20 ? "матов" : k === 1 ? "мат" : k >= 2 && k <= 4 ? "мата" : "матов";
    $("#sw_count").classList.toggle("off", !d.on);
    $("#sw_last").innerHTML = d.last ? `последнее: <q>${esc(d.last.text)}</q> → +${d.last.n}` : "";
  }
  $("#shout_sens").addEventListener("input", (e) => { cfg.shout_sens = +e.target.value; labels(); set({ shout_sens: cfg.shout_sens }); });
  $("#mic").addEventListener("change", (e) => { set({ device: e.target.value || null }); micWarn(e.target.value); });
  for (const card of all("[data-service]")) {
    const service = card.dataset.service;
    card.querySelector(".login").onclick = () => send({ c:"integration", action:"login", service });
    card.querySelector(".logout").onclick = () => send({ c:"integration", action:"logout", service });
  }

  const events = {donation:"Донат", follow:"Фоллов", sub:"Подписка", resub:"Продление", raid:"Рейд"};
  const reactions = {heart:"Сердечко", money:"Считает деньги", ...EMO, eat:"Еда", talk:"Речь", shout:"Крик", idle:"Покой"};
  $("#eventTests").innerHTML = Object.entries(events).map(([kind, label]) =>
    `<div class="line"><label for="event-${kind}">${label}</label>
      <select id="event-${kind}" data-event="${kind}">${Object.entries(reactions).map(([key, title]) =>
        `<option value="${key}">${title}</option>`).join("")}</select>
      <button data-test="${kind}" aria-label="Проверить в OBS · ${label}">Проверить</button></div>`).join("");
  all("[data-event]").forEach(el => el.onchange = () => {
    cfg.event_reactions[el.dataset.event] = el.value;
    set({event_reactions: {[el.dataset.event]: el.value}});
    flush();
  });
  let overlays = 0;
  function showAlert(request) {
    stopSample();
    tryOn(null);
    flush();
    $("#eventNote").textContent = overlays ? "Отправлено. Жду показа в оверлее…" : "Сейчас работает только предпросмотр. Проверь источник «Браузер» в OBS.";
    send({c:"integration", ...request});
  }
  $("#checkDonation").onclick = () => showAlert({action:"test",service:"da",kind:"donation"});
  const search = $("#findDonation"), list = $("#donationList"), pageSelect = $("#donationPage");
  const expanded = new Set(), pageSize = 5;
  const replayHint = "«Повторить» снова покажет событие в эфире. Списаний нет.";
  const historyView = () => ({rows:[], query:"", filter:"", page:0, scroll:0, note:"", timer:null});
  const journals = {da:historyView(), twitch:historyView()};
  const serviceTitle = {da:"DonationAlerts", twitch:"Twitch"};
  let source = "da", waitingReplay = false;
  function historyStatus() {
    const view = journals[source], count = view.rows.length;
    const service = serviceTitle[source];
    const empty = view.connected ? "Здесь появятся новые события." : "Подключи " + service + " в разделе «Подключения» ниже.";
    $("#reloadDonations").disabled = $("#olderDonations").disabled = !!view.timer;
    $("#olderDonations").hidden = !view.more;
    $("#historyState").classList.toggle("empty", !view.note && !view.timer);
    $("#historyState").textContent = view.note || (!count ? empty : "");
    $("#historyTools").hidden = $("#replayNote").hidden = !count;
    if (!waitingReplay) $("#replayNote").textContent = replayHint;
  }

  function requestHistory(action) {
    const service = source, view = journals[service];
    view.note = action === "older" ? "Загружаю старые донаты…" : "Обновляю список…";
    clearTimeout(view.timer);
    view.timer = setTimeout(() => {
      view.timer = null;
      view.note = "Жду ответа " + serviceTitle[service] + ". Можно повторить запрос.";
      if (source === service) historyStatus();
    }, 16000);
    historyStatus();
    send({c:"integration",service,action});
  }
  $("#reloadDonations").onclick = () => requestHistory("refresh");
  $("#olderDonations").onclick = () => requestHistory("older");
  $("#mirror_cat").addEventListener("change", () => { showSkin(); flush(); });
  $("#donation_messages").addEventListener("change", () => { updateVoiceNote(); flush(); });
  $("#donation_voice").addEventListener("change", () => {
    stopSample();
    labels();
    if (source === "da") for (const row of list.children) showVoiceInfo(row, row.dataset.id);
    flush();
  });
  let daVoice = { clips:[] };
  const voiceAction = (action, data = {}) => send({ c:"integration", service:"da", action, ...data });
  function updateVoiceNote() {
    const hint = $("#voiceWarning");
    hint.hidden = !cfg?.donation_voice && !daVoice.linked;
    hint.textContent = !cfg?.donation_voice || !cfg?.donation_messages
      ? (daVoice.linked ? "Для дорожек DA включи текст в эфире и озвучку донатов." : "Кот произносит только имя и сумму.")
      : daVoice.linked ? "Если голос неизвестен, приоритет у дорожки DA. Без неё донат читает кот."
      : "Все текстовые донаты читает кот. Для голосов зрителей подключи ссылку оповещений DA.";
  }
  function showVoiceInfo(row, id) {
    row.querySelector(".audioInfo")?.remove();
    const clip = daVoice.clips.find(v => v.id === id);
    if (!clip) return;
    const info = document.createElement("div"), tag = document.createElement("small");
    info.className = "audioInfo";
    tag.textContent = clip.standard ? "Обычный голос → кот" : clip.known ? "Есть дорожка DA" : "Есть дорожка DA · голос не указан";
    info.append(tag);
    if (clip.known && !clip.standard) {
      const button = document.createElement("button");
      button.className = "plain";
      button.textContent = "Считать этот голос обычным";
      button.title = "Для этого голоса будет использоваться кот";
      button.onclick = () => voiceAction("markStandard", {id});
      info.append(button);
    }
    if (!clip.standard && cfg?.donation_voice) {
      const button = document.createElement("button");
      button.className = "plain";
      button.textContent = "Повторить котом";
      button.onclick = () => {
        waitingReplay = true;
        showAlert({action:"replayCat",service:"da",id});
        $("#replayNote").textContent = $("#eventNote").textContent;
      };
      info.append(button);
    }
    row.append(info);
  }
  function widgetVoice(d) {
    daVoice = d;
    const badge = $("#daVoiceBadge");
    badge.textContent = !d.linked ? "Не подключён" : d.online ? "Канал открыт" : "Подключение…";
    badge.classList.toggle("ready", !!d.online);
    if (d.linked || !d.loggedIn) $("#daVoiceURL").value = "";
    $("#daVoiceForm").hidden = $("#daVoiceHelp").hidden = !!d.linked;
    $("#linkVoice").disabled = !d.loggedIn;
    $("#daVoiceControls").hidden = !d.linked;
    $("#resetStandard").hidden = !d.standard;
    $("#daVoiceNote").textContent = d.note || (d.loggedIn ? "Ссылка хранится на этом ПК под защитой Windows." : "Сначала войди через DonationAlerts.");
    updateVoiceNote();
    if (source === "da") for (const row of list.children) showVoiceInfo(row,row.dataset.id);
  }
  $("#linkVoice").onclick = () => {
    const input = $("#daVoiceURL");
    voiceAction("linkVoice", {url:input.value.trim()});
    input.value = "";
  };
  $("#daVoiceURL").onkeydown = e => { if (e.key === "Enter") $("#linkVoice").click(); };
  $("#unlinkVoice").onclick = () => voiceAction("unlinkVoice");
  $("#resetStandard").onclick = () => voiceAction("resetStandard");
  $("#daVoiceOptions").ontoggle = () => { $("#daVoiceURL").value = ""; };
  const sampleVoice = new CatVoice(), sampleStatus = $("#voiceStatus");
  const sampleHint = sampleStatus.textContent;
  let testingVoice = false;
  function stopSample(error) {
    sampleVoice.stop();
    testingVoice = false;
    $("#previewVoice span").textContent = "Послушать";
    $("#previewVoice").disabled = !cfg?.voice_volume;
    sampleStatus.textContent = error || sampleHint;
    sampleStatus.classList.toggle("warn", !!error);
  }
  $("#previewVoice").onclick = () => {
    if (testingVoice) return stopSample();
    testingVoice = true;
    $("#previewVoice span").textContent = "Остановить";
    sampleStatus.textContent = sampleHint;
    sampleVoice.play("sample?" + cfg.voice_pitch, cfg.voice_volume, stopSample);
  };
  $("#voiceOptions").ontoggle = () => { if (!$("#voiceOptions").open) stopSample(); };
  window.addEventListener("hashchange", () => stopSample());

  function chooseHistory(service) {
    journals[source].scroll = list.scrollTop;
    source = service;
    waitingReplay = false;
    const view = journals[source], twitch = service === "twitch";
    all("[data-history]").forEach(b => b.setAttribute("aria-pressed", String(b.dataset.history === service)));
    $("#reloadDonations span").textContent = twitch ? "Обновить фолловеров" : "Обновить";
    $("#twitchInfo").hidden = $("#twitchKind").hidden = !twitch;
    $(".broadcast").hidden = $("#voicePanel").hidden = $("#withText").hidden = twitch;
    if (twitch) stopSample();
    search.value = view.query;
    search.placeholder = twitch ? "Поиск по нику" : "Поиск по донатам";
    search.title = twitch ? "Ник или тип события" : "Ник, текст, сумма или номер";
    search.setAttribute("aria-label", search.title);
    historyStatus();
    showPage(view.page);
    list.scrollTop = view.scroll;
  }
  all("[data-history]").forEach(b => b.onclick = () => chooseHistory(b.dataset.history));
  const typeNames = {follow:"Фоллов", sub:"Подписка", gift:"Подарочная подписка", resub:"Продление", raid:"Рейд"};
  const typeIcons = {follow:"heart", sub:"star", gift:"gift", resub:"refresh", raid:"wave"};
  const localTime = new Intl.DateTimeFormat("ru-RU", {dateStyle:"short", timeStyle:"medium"});
  function eventRow(item) {
    const row = document.createElement("article");
    row.dataset.id = item.id;
    row.innerHTML = `<div><div class="line donor"><b></b><strong></strong></div><small></small></div>
      <button class="replay">${icon("undo")}<span>Повторить</span></button>`;
    const name = item.name || "Аноним", label = item.amount || typeNames[item.type];
    row.querySelector("b").textContent = name;
    row.querySelector("strong").textContent = label;
    if (source === "twitch") {
      row.className = "twitchRow";
      const badge = document.createElement("span");
      badge.className = "typeIcon";
      badge.dataset.kind = item.type;
      badge.innerHTML = icon(typeIcons[item.type]);
      row.prepend(badge);
      const time = Date.parse(item.date);
      const audience = item.kind === "raid" && item.viewers != null ? "Зрителей · " + item.viewers : "";
      row.querySelector("small").textContent = [Number.isFinite(time) && localTime.format(time), audience].filter(Boolean).join(" · ");
    } else {
      const date = (item.date || "").replace(/^(\d{4})-(\d{2})-(\d{2})[ T](\d\d:\d\d).*$/, "$3.$2.$1 · $4");
      row.querySelector("small").textContent = [date, "№ " + item.id, item.recording ? "Голосовая запись" : !item.message && "Без текста"].filter(Boolean).join(" · ");
    }
    const replay = row.querySelector(".replay");
    replay.setAttribute("aria-label", "Повторить в эфире · " + name + " · " + label);
    replay.onclick = () => {
      waitingReplay = true;
      showAlert({action:"replay",service:source,id:item.id});
      $("#replayNote").textContent = $("#eventNote").textContent;
    };
    if (item.message) {
      const body = document.createElement("div");
      body.className = "donationText";
      row.append(body);
      const chars = Array.from(item.message);
      const short = chars.slice(0, 150).join("").split("\n").slice(0, 3).join("\n");
      if (short.length === item.message.length) {
        body.textContent = item.message;
      } else {
        const expand = document.createElement("button");
        expand.className = "plain expand";
        const update = () => {
          const open = expanded.has(item.id);
          body.textContent = open ? item.message : short.trimEnd() + "…";
          expand.setAttribute("aria-expanded", String(open));
          expand.textContent = open ? "Свернуть" : "Читать полностью";
        };
        expand.onclick = () => {
          if (expanded.has(item.id)) expanded.delete(item.id);
          else expanded.add(item.id);
          update();
        };
        update();
        row.append(expand);
      }
    }
    if (source === "da") showVoiceInfo(row,item.id);
    return row;
  }

  function showPage(index, keepPosition = false) {
    const view = journals[source], query = view.query.toLowerCase().trim();
    if (view.pending) {
      view.rows = view.pending;
      view.pending = null;
    }
    $("#showNew").hidden = true;
    const filtered = view.rows.filter(item => {
      if (view.filter === "text" ? !item.message : view.filter && item.type !== view.filter) return false;
      return item.search.includes(query);
    });
    const total = filtered.length;
    const pages = Math.ceil(total / pageSize);
    const anchor = keepPosition && (view.page || list.scrollTop || (source === "da" && expanded.size)) && list.firstChild?.dataset.id;
    if (anchor) {
      const position = filtered.findIndex(item => item.id === anchor);
      if (position >= 0) index = Math.floor(position / pageSize);
    }
    const pageIndex = Math.max(0, Math.min(index, pages - 1));
    view.page = pageIndex;
    const start = pageIndex * pageSize;
    const rows = filtered.slice(start, start + pageSize);
    $("#historyRange").textContent = total ? `${start + 1}–${start + rows.length} из ${total}` : "Ничего не найдено";
    $("#historyPages").hidden = pages <= 1;
    $("#prevDonations").disabled = pageIndex === 0;
    $("#nextDonations").disabled = pageIndex + 1 >= pages;
    if (pages !== pageSelect.length) {
      pageSelect.replaceChildren(...Array.from({ length: pages }, (_, i) => new Option(`${i + 1} / ${pages}`, String(i))));
    }
    pageSelect.selectedIndex = pageIndex;
    const scroll = keepPosition ? list.scrollTop : 0;
    list.replaceChildren(...rows.map(eventRow));
    list.scrollTop = scroll;
  }
  $("#showNew").onclick = () => {
    const view = journals[source];
    view.query = search.value = "";
    view.filter = "";
    if (source === "da") $("#withText").setAttribute("aria-pressed", "false");
    else $("#twitchKind").value = "";
    showPage(0);
  };
  pageSelect.onchange = () => showPage(+pageSelect.value);
  $("#prevDonations").onclick = () => showPage(journals[source].page - 1);
  $("#nextDonations").onclick = () => showPage(journals[source].page + 1);
  search.oninput = () => { journals[source].query = search.value; showPage(0); };
  $("#withText").onclick = () => {
    journals.da.filter = journals.da.filter ? "" : "text";
    $("#withText").setAttribute("aria-pressed", String(!!journals.da.filter));
    showPage(0);
  };
  $("#twitchKind").onchange = e => { journals.twitch.filter = e.target.value; showPage(0); };

  function updateHistory(service, d) {
    const view = journals[service];
    const manual = !!view.timer;
    clearTimeout(view.timer);
    view.timer = null;
    view.more = d.more;
    view.note = d.note || "";
    const count = d.items.length;
    $(service === "da" ? "#historyCount" : "#twitchCount").textContent = count;
    if (!count) {
      view.query = view.filter = "";
      view.page = view.scroll = 0;
      if (service === source) { search.value = ""; waitingReplay = false; }
      if (service === "da") $("#withText").setAttribute("aria-pressed", "false");
      else $("#twitchKind").value = "";
    }
    if (service === "da") {
      for (const id of expanded) if (!d.items.some(item => item.id === id)) expanded.delete(id);
    }
    const rows = d.items.map(item => {
      const type = item.gift ? "gift" : item.kind;
      const fields = [item.name || "Аноним", item.message, item.amount, typeNames[type], item.date];
      if (service === "da") fields.push(item.id);
      return {...item, type, search:fields.join(" ").toLowerCase()};
    });
    // Сохраняем видимые строки под курсором, пока владелец выбирает повтор.
    // Держим только один свежий снимок, даже если подряд пришло много событий.
    const reading = source === service && list.childElementCount &&
      (view.page || list.scrollTop || list.matches(":hover, :focus-within") || list.querySelector('[aria-expanded="true"]'));
    if (!manual && reading && count && rows[0].id !== view.rows[0]?.id &&
        Array.from(list.children).every(el => rows.some(item => item.id === el.dataset.id))) {
      view.pending = rows;
      $("#showNew").hidden = false;
      return;
    }
    view.pending = null;
    view.rows = rows;
    if (source === service) {
      historyStatus();
      showPage(view.page, true);
    }
  }
  all("[data-test]").forEach(btn => btn.onclick = () => {
    const kind = btn.dataset.test;
    showAlert({ action:"test", service:kind === "donation" ? "da" : "twitch", kind });
  });

  function controls() {
    const active = ready && cfg?.listening;
    $("#listenText").textContent = cfg?.listening ? "Включён" : "Выключен";
    $("#calibBtn").disabled = !active || !!rec;
    for (const id of ["mic","refresh","listening","mic_gain_db","talk_db","shout_db"]) {
      $("#" + id).disabled = !!rec || !!calib || (id === "shout_db" && netShout);
    }
    for (const [k, title] of Object.entries(TRAIN)) {
      const btn = $('[data-rec="' + k + '"]');
      const count = training?.counts[k] || 0;
      const cancel = rec?.countdown && rec.key === k;
      btn.disabled = !cancel && (!active || !!calib || !!rec || !!training?.busy);
      if (btn.classList.contains("cancel") !== !!cancel) {
        btn.classList.toggle("cancel", !!cancel);
        btn.innerHTML = cancel ? "Отменить" : icon("mic") + " Записать · " + recSec(k) + " с";
        btn.setAttribute("aria-label", (cancel ? "Отменить · " : "Записать · ") + title);
      }
      btn.closest(".train").classList.toggle("active", rec?.key === k);
      for (const el of all(`[data-last="${k}"],[data-del="${k}"]`)) el.disabled = !count || !!rec || !!training?.busy;
    }
    $("#shoutMarkWrap").hidden = $("#micMeter .s").hidden = netShout;
    $("#shoutNote").textContent = netShout ? "Крик определяет личная модель." : "";
    $("#shout_sens").disabled = !netShout;
    for (const el of all("[data-sens]")) {
      const k = el.dataset.sens;
      el.disabled = !cfg?.emotions[k].on || (["sad","surprise"].includes(k) && !training?.classes?.includes(k));
    }
    const byWords = ["sad","surprise"].filter(k => !training?.classes?.includes(k)).map(k => EMO[k]);
    $("#emoHint").textContent = [
      byWords.length ? byWords.join(" и ").toLowerCase().replace(/^./, c => c.toUpperCase()) + " — по словам до обучения." : "",
      !netShout ? "Порог крика — в настройках микрофона." : ""
    ].join(" ").trim();
    $("#trainMic").textContent = active ? "Микрофон ↗" : "К микрофону ↗";
  }

  function recEnd(text) {
    rec = null;
    $("#trainBox").textContent = text;
    controls();
  }
  all("[data-rec]").forEach(b => b.onclick = async () => {
    const k = b.dataset.rec;
    if (rec?.countdown && rec.key === k) return recEnd("Запись отменена");
    if (rec || calib || !ready) return;
    const me = rec = { key: k, countdown: true };
    const box = $("#trainBox");
    controls();
    for (let i = 3; i > 0; i--) {
      if (rec !== me) return;
      box.textContent = `${TRAIN[k]} · приготовься · ${i}`;
      await sleep(1000);
    }
    if (rec !== me) return;
    me.countdown = false;
    controls();
    send({ c: "train", e: k });
    for (let i = recSec(k); i > 0; i--) {
      if (rec !== me) return;
      box.textContent = `● Запись · ${TRAIN[k]} · ${i} с`;
      await sleep(1000);
    }
    if (rec !== me) return;
    box.textContent = "Обработка…";
    await sleep(15000);
    if (rec === me) recEnd("Нет ответа. Повтори запись.");
  });
  all("[data-last]").forEach(b => b.onclick = () => {
    if (confirm(`Удалить последнюю запись «${TRAIN[b.dataset.last]}»?`)) send({ c: "untrain", e: b.dataset.last + "#last" });
  });
  document.querySelectorAll("[data-del]").forEach((b) => b.addEventListener("click", () => {
    if (confirm(`Удалить все записи «${TRAIN[b.dataset.del]}»?`)) send({ c: "untrain", e: b.dataset.del });
  }));
  const heardText = (list) => (list || []).filter(([n]) => RU[n]).map(([n, p]) => `${RU[n]} ${Math.round(p * 100)}%`).join(" · ");


  function onTrain(d) {
    training = d;
    const counts = d.counts;
    const basic = [];
    for (const k in TRAIN) {
      const n = counts[k] || 0, acc = d.acc[k], other = d.confused[k];
      const fallback = k !== "neutral" && acc != null && !d.classes?.includes(k);
      if (fallback) basic.push(k);
      $('[data-cnt="' + k + '"]').textContent = n + " шт.";
      const el = $('[data-acc="' + k + '"]');
      el.className = acc == null ? "" : fallback ? "mid" : "good";
      el.textContent = acc != null ? `${acc}% · ${fallback ? "базовый режим" : "точность"}`
        : n === 1 ? "Ещё 1 запись" : n > 1 ? "Нужны другие примеры" : "";
      el.title = other ? "Путает с «" + CLS[other] + "»" : "";
    }
    const message = (counts.neutral || 0) < 2 ? "Начни с двух записей обычной речи."
      : d.overall == null ? "Запиши одну эмоцию дважды."
      : basic.length ? "Добавь примеры · " + basic.map(k => CLS[k]).join(", ")
      : `Точность на записях · ${d.overall}%`;
    $("#overall").textContent = d.busy ? "Проверка записей…" : message;
    if (d.done && rec && !rec.countdown && rec.key === d.done.e) recEnd("Запись добавлена · " + TRAIN[rec.key]);
    controls();
  }

  // Калибровка использует тот же сигнал, что и шкала. При отмене пороги не меняются.
  const steps = all(".steps li");
  const phaseNames = ["Помолчи", "Говори обычным голосом", "Покричи"];
  const durations = [4,7,5];
  function cancelCalibration(message = "") {
    calib = null;
    steps.forEach((li, i) => { li.className = ""; li.querySelector("small").textContent = durations[i] + " с"; });
    $("#calib").textContent = message;
    $("#calibBtn span").textContent = "Начать настройку";
    $("#calibBtn i").hidden = false;
    $("#calibBtn").classList.add("primary");
    controls();
  }
  $("#calibBtn").onclick = async () => {
    if (calib) return cancelCalibration();
    const me = calib = { values: [] };
    controls();
    $("#calibBtn span").textContent = "Отменить";
    $("#calibBtn i").hidden = true;
    $("#calibBtn").classList.remove("primary");
    const measurements = [];
    for (let i = 0; i < steps.length; i++) {
      steps[i].className = "current";
      me.values = [];
      $("#calib").textContent = phaseNames[i];
      for (let t = durations[i]; t > 0; t--) {
        steps[i].querySelector("small").textContent = t + " с";
        await sleep(1000);
        if (calib !== me) return;
      }
      if (!me.values.length) return cancelCalibration("Нет сигнала. Проверь микрофон.");
      measurements.push(me.values.sort((a,b) => a-b));
      steps[i].className = "done";
      steps[i].querySelector("small").textContent = "✓";
    }
    const [quiet, talk, loud] = measurements;
    const q = (a,p) => a.length ? a[Math.floor(a.length * p)] : -100;
    const noise = q(quiet, 0.95);
    const speech = talk.filter((v) => v > noise + 6), shout = loud.filter((v) => v > noise + 6);
    if (speech.length < 10) return cancelCalibration("Не слышно речи. Проверь микрофон и повтори.");
    // Тихий источник: сначала усиление, чтобы речь была около −28 дБ, и все замеры сдвигаем на него.
    const add = Math.round(Math.max(0, Math.min(40 - cfg.mic_gain_db, -28 - q(speech, 0.5))));
    if (add > 0) { for (const a of [speech, shout]) a.forEach((v, i) => a[i] = v + add); cfg.mic_gain_db += add; set({ mic_gain_db: cfg.mic_gain_db }); }
    const noiseG = noise + add;
    const tMed = q(speech, 0.5), tHi = q(speech, 0.9), sMed = q(shout, 0.5);
    const talk_db = Math.round(Math.max(-72, Math.min(-7, noiseG + 8, tMed - 8)));
    const sh = shout.length > 5 && sMed > tHi + 2 ? (tHi + sMed) / 2 : tHi + 4;
    const shout_db = Math.round(Math.min(-1, Math.max(-55, talk_db + 6, sh)));
    Object.assign(cfg, { talk_db, shout_db }); fill(); set({ talk_db, shout_db });
    cancelCalibration(`Готово · речь от ${talk_db} дБ` + (netShout ? "" : ` · крик от ${shout_db} дБ`));
  };
  function micWarn(name) {
    $("#micWarn").textContent = /mix|virtual|stream|wave link|voicemeeter|cable/i.test(name || "")
      ? "Звук игры в миксе может мешать распознаванию." : "";
  }

  function status(text, ok, warning = "") {
    ready = ok;
    $("#status").textContent = text;
    $("#status").classList.toggle("ok", ok);
    $("#warning").hidden = !warning;
    $("#warning").textContent = warning;
    if (!ok && calib) cancelCalibration();
    if (!ok && rec?.countdown) recEnd("Запись отменена");
    controls();
  }
  function onMsg(d) {
    if (d.t === "cfg") {
      cfg = deep(d.cfg, pending);
      $("main").inert = false;
      $("#url").value = d.url;
      $("#quickCopy").disabled = false;
      $("#showObs").disabled = !preview;
      $("#resetObs").disabled = false;
      fill();
      if (Object.keys(pending).length) flush();
      if ($("#save").textContent && !Object.keys(pending).length) {
        $("#save").textContent = "Сохранено";
        clearTimeout(saveTimer);
        saveTimer = setTimeout(() => $("#save").textContent = "", 1600);
      }
      $("#busyKeys").textContent = d.busyHotkeys?.length ? `Заняты · Ctrl+Alt+${d.busyHotkeys.join(", Ctrl+Alt+")}` : "";
    } else if (d.t === "status") {
      const normal = d.ok && d.text.startsWith("Слушаю:");
      const note = normal || ["На паузе","Загрузка…"].includes(d.text) ? "" : d.text;
      status(d.ok ? "Слушаю" : note ? "Ошибка" : d.text, d.ok, note);
    }
    else if (d.t === "mics") {
      const list = d.list || [];
      $("#mic").innerHTML = [`<option value="">${!d.selected && d.current ? `${esc(d.current)} · Windows` : "По умолчанию (Windows)"}</option>`,
        ...list.map((n) => `<option value="${esc(n)}"${n === d.selected ? " selected" : ""}>${esc(n)}</option>`)].join("");
      micWarn(d.selected || d.current);
    }
    else if (d.t === "obs") {
      const ok = d.status === "ok";
      $("#obsState").textContent = ok ? "OBS подключён" : d.status;
      $("#obsState").classList.toggle("ok", ok);
    }
    else if (d.t === "widgetVoice") widgetVoice(d);
    else if (d.t === "donations") updateHistory("da", d);
    else if (d.t === "twitchHistory") updateHistory("twitch", d);
    else if (d.t === "overlays") {
      overlays = d.count;
      $("#overlayState").textContent = overlays ? "Оверлей подключён" : "Нет внешнего оверлея";
      $("#overlayState").className = overlays ? "good" : "warn";
      if (!overlays) $("#eventNote").textContent = "Открой сцену с источником Vox в OBS. Предпросмотр здесь не учитывается.";
      else $("#eventNote").textContent = "Тест виден на стриме. Деньги и вход в аккаунт не нужны.";
    }
    else if (d.t === "presented" || d.t === "eventNote") {
      const text = d.t === "presented" ? "Оверлей начал показ · " + new Date().toLocaleTimeString("ru-RU") : d.text;
      $("#eventNote").textContent = text;
      if (waitingReplay) { $("#replayNote").textContent = text; waitingReplay = false; }
    }
    else if (d.t === "integration") {
      const card = document.querySelector(`[data-service="${d.service}"]`);
      const note = card.querySelector(".serviceStatus");
      note.textContent = d.text;
      note.classList.toggle("good", d.ok);
      card.querySelector(".logout").hidden = !d.canLogout;
      const login = card.querySelector(".login");
      journals[d.service].connected = d.canLogout;
      if (source === d.service && !journals[source].rows.length) historyStatus();
      login.disabled = false;
      login.textContent = d.ok ? "Сменить аккаунт" : "Войти";
      login.setAttribute("aria-label", login.textContent + " · " + serviceTitle[d.service]);
      card.querySelector(".logout").setAttribute("aria-label", "Отключить " + serviceTitle[d.service]);
      login.classList.toggle("primary", !d.ok);
    }
    else if (d.t === "train") onTrain(d);
    else if (d.t === "swears") onSwears(d);
    else if (d.t === "update") onUpdate(d);
    else if (d.t === "training" && d.state === "error") recEnd(d.text);
    else if (d.t === "m") {
      if (calib) calib.values.push(d.db);
      lastMeter = d;
      meter(d);
    }
  }

  // Не обновляем скрытые шкалы и расшифровку при каждом сообщении.
  const VOICE = { quiet: "Тишина", talk: "Речь", shout: "Крик" };
  function meter(d) {
    if (document.hidden) return;
    if (page === "s-voice") {
      const id = "#mic", db = d.db;
      $(id + "Meter i").style.width = pct(db);
      $(id + "Db").textContent = db > -99 ? db.toFixed(0) + " дБ" : "—";
    }
    if (page === "s-emo") {
      for (const k in d.sc) {
        const bar = $('[data-m="' + k + '"] i');
        if (bar) bar.style.width = Math.min(100, d.sc[k] / 1.5 * 100) + "%";
      }
    }
    if (d.net !== netShout) { netShout = d.net; controls(); }
    if (d.v !== voice || $("#voiceChip").textContent !== VOICE[d.v]) {
      voice = d.v;
      $("#voiceChip").className = voice;
      $("#voiceChip").textContent = VOICE[voice];
    }
    if (d.e !== emo) { emo = d.e; showEmotion(); }
    if ($("#diagnostics").open) {
      const said = d.said;
      $("#said").textContent = d.asr !== "ready" ? (d.asr === "loading" ? "Загрузка…" : d.asr)
        : !said ? "Пока нет слов" : (said.text || "Без слов") + (said.e ? " → " + ACTION[said.e] : "");
      $("#guess").textContent = !d.guess?.length ? "" : d.fam < 0.5 ? "Незнакомый звук"
        : d.guess.map(([c,p]) => `${CLS[c]} ${Math.round(p * 100)}%`).join(" · ");
      $("#heard").textContent = heardText(d.heard);
    }
  }
  $("#diagnostics").ontoggle = () => { if (lastMeter) meter(lastMeter); };
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) flush();
    else if (lastMeter) meter(lastMeter);
  });
  function connect() {
    ws = new WebSocket(`ws://${location.host}/ws?settings`);
    ws.onmessage = m => onMsg(JSON.parse(m.data));
    ws.onclose = () => {
      stopSample();
      widgetVoice({clips:[]});
      $("main").inert = true;
      overlays = 0;
      for (const name of Object.keys(journals)) updateHistory(name, {items:[]});
      $("#quickCopy").disabled = true;
      $("#showObs").disabled = true;
      $("#resetObs").disabled = true;
      $("#save").textContent = "";
      tryOn(null);
      lastMeter = null;
      voice = "quiet";
      emo = "none";
      showEmotion();
      $("#voiceChip").textContent = "Нет связи";
      $("#voiceChip").className = "";
      $("#micMeter i").style.width = "0";
      $("#micDb").textContent = "—";
      if (rec) recEnd("Связь прервана");
      status("Нет связи", false, "Запусти Vox из меню «Пуск». Подключение восстановится автоматически.");
      setTimeout(connect, 2000);
    };
  }
  $("main").inert = true;
  $("#quickCopy").disabled = true;
  $("#resetObs").disabled = true;
  navigate();
  connect();
})();
