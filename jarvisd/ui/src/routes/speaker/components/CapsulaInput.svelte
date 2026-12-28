<script>
  import { onMount } from "svelte";
  import { api } from "#helpers/core.js";

  const path = "/api/capsula/input";
  const controller = new AbortController();
  const options = { signal: controller.signal };
  let status = $state.raw(null);
  let saving = $state(false);
  let error = $state("");
  let recent = $derived(status?.history.filter(s => s.source === status.source && s.time >= status.history.at(-1).time - 20000) ?? []);
  let last = $derived(recent.at(-1));
  let best = $derived(recent.reduce((best, s) => (s.probability ?? -1) > (best?.probability ?? -1) ? s : best, null));

  function score(s) {
    return s?.probability == null ? "—" : (s.probability * 100).toFixed(5) + "%";
  }

  let version = 0;
  async function refresh() {
    const id = ++version;
    try {
      const result = await api("GET", path, undefined, options);
      if (id === version) {
        status = result;
        error = "";
      }
    } catch (e) {
      if (id === version) error = e.message;
    }
  }

  async function select(event) {
    const source = event.currentTarget.value;
    saving = true;
    version++;
    try {
      await api("PUT", path, { source }, options);
      await refresh();
    } catch (e) {
      error = e.message;
    } finally {
      saving = false;
    }
  }
  onMount(() => {
    let timer;
    async function tick() {
      if (!saving && !document.hidden) await refresh();
      if (!controller.signal.aborted) timer = setTimeout(tick, 750);
    }
    void tick();
    return () => { controller.abort(); clearTimeout(timer); };
  });
</script>

<div class="f">
  <label for="capsula-input">Микрофон Капсулы</label>
  <select id="capsula-input" value={status?.source ?? "speex"} disabled={!status || saving} onchange={select}>
    <option value="speex">Speex · обработанный голос</option>
    <option value="mics:all">Все 6 · YaJarvis · порог 90%</option>
    {#each [1,2,3,4,5,6] as n}
      <option value={"mics:" + n}>Микрофон {n} · фильтр YaJarvis</option>
    {/each}
  </select>
  <small>Выбор сохраняется. Отдельные каналы могут улавливать звук динамика.</small>
</div>
{#if error}
  <p class="err">{error}</p>
{:else if status}
  {#if !status.online}
    <p class="err">Нет звука от PulseAudio. Попробуйте выбрать Speex.</p>
  {:else if status.muted}
    <p>Микрофон выключен</p>
  {:else if status.active !== status.source || !last}
    <p>Ждём сигнал от выбранного микрофона…</p>
  {:else}
    <div class="readings">
      <b>Уровень {last.rms.toFixed(1)} дБFS · пик {last.peak.toFixed(1)} дБFS</b>
      <meter aria-label="Уровень микрофона" min="-70" max="0" value={Math.max(-70,last.rms)}></meter>
      <span>Оценка модели за 0,5 с — {score(last)}</span>
      {#if last.baseline}
        <small>Без фильтра за 0,5 с — {(Math.max(...last.baseline)*100).toFixed(5)}%.
          Срабатываний за 20 с без фильтра — {recent.reduce((n,s) => n + s.baseline_hits, 0)}. Кольцом управляет YaJarvis с фильтром.</small>
      {/if}
      <span>Максимум за 20 с — {score(best)} · срабатываний {recent.reduce((n,s) => n+s.hits,0)}</span>
      {#if last.probability == null}<small>Детектор сейчас не оценивает сигнал.</small>{/if}
      {#if recent.some(s => s.clipped > 0)}<small class="err">Сигнал достиг предела. Проверьте усиление.</small>{/if}
      {#if status.source === "mics:all"}
        <small>Порог 90% для каждого канала. Уровень звука показан для №6. Регулятор чувствительности действует в одиночном режиме.</small>
        {#if last.channels}
          <span>{last.channels.map((p,i) => "№" + (i+1) + " " + (p*100).toFixed(2) + "%").join(" · ")}</span>
        {/if}
      {:else}
        <small>Чувствительность {status.sensitivity}/10</small>
      {/if}
      <details>
        <summary>Последние измерения</summary>
        <table>
          <thead><tr><th>Время</th><th>Вход</th><th>дБFS</th><th>Оценка</th></tr></thead>
          <tbody>
            {#each status.history.slice(-40).reverse() as row}
              <tr><td>{new Date(row.time).toLocaleTimeString("ru-RU")}</td><td>{row.source}</td><td>{row.rms.toFixed(1)}</td><td>{score(row)}{row.hits ? " ✓" : ""}</td></tr>
            {/each}
          </tbody>
        </table>
      </details>
    </div>
  {/if}
{/if}
<style>
  .readings { display:grid; gap:6px; font-variant-numeric:tabular-nums; margin-block:12px; }
  table { width:100%; text-align:left; font-size:0.85em; }
  meter { width:100%; height:14px; }
</style>
