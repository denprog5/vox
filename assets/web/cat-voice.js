// Общий проигрыватель оверлея и ручной пробы в настройках. Без опроса и AudioContext.
class CatVoice {
  setVolume(value) {
    if (this.player) this.player.volume = Math.max(0, Math.min(1, value / 100));
  }

  stop() {
    clearTimeout(this.timeout);
    this.request?.abort();
    this.request = null;
    const player = this.player;
    if (player) {
      this.player = null;
      player.onended = player.onerror = null;
      player.pause();
      URL.revokeObjectURL(player.src);
      player.removeAttribute("src");
      player.load();
    }
  }

  async play(ticket, volume, done) {
    this.stop();
    const request = this.request = new AbortController();
    const finish = error => {
      if (request !== this.request) return;
      this.stop();
      done(error);
    };
    this.timeout = setTimeout(() => finish("Не удалось дождаться звука. Проверь подключение и голос Windows."), 12000);
    try {
      const res = await fetch("/voice/" + ticket, {method:"POST", signal:request.signal, cache:"no-store"});
      if (res.status === 204) return finish();
      if (res.status === 503) return finish(ticket.startsWith("sample?") ? await res.text() : undefined);
      if (!res.ok) return finish("Не удалось получить голос.");
      const wav = await res.blob();
      if (request.signal.aborted) return;
      const player = this.player = new Audio(URL.createObjectURL(wav));
      this.setVolume(volume);
      player.onended = () => finish();
      player.onerror = () => finish("Ошибка воспроизведения звука.");
      await player.play();
      if (request.signal.aborted) return;
      clearTimeout(this.timeout);
      this.timeout = setTimeout(() => finish(), Math.min(120000, (player.duration || 30) * 1000 + 1500));
    } catch {
      finish("Разреши воспроизведение звука в браузере или OBS.");
    }
  }
}
