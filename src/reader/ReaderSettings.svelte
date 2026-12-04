<script lang="ts">
  import Minus from '@lucide/svelte/icons/minus';
  import Plus from '@lucide/svelte/icons/plus';
  import X from '@lucide/svelte/icons/x';
  import { ACTIONS, assignable, comboOf, keyLabel, ZONE_ACTIONS, type Action, type ZoneAction } from './controls';
  import { withKey } from './input';
  import { t } from '../lib/i18n';
  import {
    contrast,
    FONTS,
    INDENTS,
    LIMITS,
    settings,
    SPACINGS,
    STATUS_ITEMS,
    TAB_FIELDS,
    THEME_CHOICES,
    THEMES,
    TURN_ANIMATIONS,
    type CustomColors,
    type ReaderSettings,
    type SettingsTab,
    type StatusItems,
    type ThemeChoice,
  } from './settings.svelte';
  import { primaryLang } from './speech.svelte';
  import { reader } from './state.svelte';

  const s = $derived(settings.values);
  const text = t.reader.text;
  const decimal = new Intl.NumberFormat(t.locale, { maximumFractionDigits: 2 });

  const tabs = $derived<SettingsTab[]>([
    ...(reader.fixedLayout ? [] : (['text'] as const)),
    'page',
    'colors',
    // Голос — у книг с текстом (у комиксов его нет).
    ...(reader.speech.available ? (['speech'] as const) : []),
    'controls',
  ]);
  const tab = $derived(tabs.includes(reader.settingsTab) ? reader.settingsTab : tabs[0]);

  $effect(() => {
    if (tab === 'text') reader.loadSystemFonts();
    if (tab === 'speech') reader.speech.prepare();
  });

  /** Язык книги: голос выбирается для него. */
  const lang = $derived(reader.speech.lang);
  const languageName = $derived.by(() => {
    try {
      return new Intl.DisplayNames([t.locale], { type: 'language' }).of(lang) ?? lang;
    } catch {
      return lang;
    }
  });
  const voice = $derived(reader.speech.voiceFor(lang));
  const ownVoices = $derived(reader.speech.voices.filter((v) => primaryLang(v.lang) === lang));
  const otherVoices = $derived(reader.speech.voices.filter((v) => primaryLang(v.lang) !== lang));
  const voiceName = (v: SpeechSynthesisVoice) => v.name.replace(/^Microsoft\s+/, '');

  function setVoice(uri: string) {
    settings.set({ ttsVoices: { ...s.ttsVoices, [lang]: uri } });
    reader.speech.refresh();
  }

  /** Шрифты системы после основных; выбранный шрифт, которого нет в системе, — тоже в списке. */
  const otherFonts = $derived.by(() => {
    const list = (reader.systemFonts ?? []).filter((font) => !FONTS.includes(font));
    if (s.font && !FONTS.includes(s.font) && !list.includes(s.font)) list.unshift(s.font);
    return list;
  });

  const themeLabels: Record<ThemeChoice, string> = {
    auto: text.themeAuto,
    light: text.themeLight,
    sepia: text.themeSepia,
    green: text.themeGreen,
    dark: text.themeDark,
    black: text.themeBlack,
    custom: text.themeCustom,
  };

  /** Образец темы на кнопке: её фон и текст («как в программе» — обычная кнопка). */
  function swatch(theme: ThemeChoice): string | null {
    if (theme === 'auto') return null;
    const colors = theme === 'custom' ? s.custom : THEMES[theme];
    return `background: ${colors.background}; color: ${colors.text}`;
  }

  const ratio = $derived(contrast(s.custom.background, s.custom.text));

  function step(key: 'fontSize' | 'lineHeight' | 'weight', direction: 1 | -1) {
    const { min, max, step } = LIMITS[key];
    const value = Math.round((s[key] + direction * step) * 10) / 10;
    settings.set({ [key]: Math.min(max, Math.max(min, value)) });
  }

  function slider<K extends 'margin' | 'marginY' | 'maxWidth' | 'brightness' | 'animationMs'>(key: K) {
    return (e: Event) => settings.set({ [key]: Number((e.currentTarget as HTMLInputElement).value) } as Partial<ReaderSettings>);
  }

  /** Выбор «как в книге» или числа в em. */
  function optional(key: 'indent' | 'spacing') {
    return (e: Event) => {
      const value = (e.currentTarget as HTMLSelectElement).value;
      settings.set({ [key]: value === '' ? null : Number(value) });
    };
  }

  function setCustom(key: keyof CustomColors, value: string) {
    settings.set({ custom: { ...s.custom, [key]: value.toLowerCase() } });
  }

  function setZone(index: number, action: ZoneAction) {
    settings.set({ zones: s.zones.map((zone, i) => (i === index ? action : zone)) });
  }

  /** Действие, которому записывается клавиша (следующее нажатие). */
  let capturing = $state<Action | null>(null);
  /** Клавиша перешла от другого действия — сказать об этом. */
  let moved = $state<{ combo: string; from: Action } | null>(null);

  function capture(action: Action) {
    stopCapture();
    moved = null;
    capturing = action;
    window.addEventListener('keydown', onCaptureKey, true);
  }

  function stopCapture() {
    capturing = null;
    window.removeEventListener('keydown', onCaptureKey, true);
  }

  /** Нажатие при записи не доходит до читалки; Esc отменяет запись, одни модификаторы — ждём клавишу. */
  function onCaptureKey(e: KeyboardEvent) {
    e.preventDefault();
    e.stopImmediatePropagation();
    if (e.key === 'Escape') {
      stopCapture();
      return;
    }
    const combo = comboOf(e);
    const action = capturing;
    if (!combo || !action || !assignable(combo)) return;
    const from = settings.assignKey(action, combo);
    moved = from ? { combo, from } : null;
    stopCapture();
  }

  $effect(() => stopCapture);
</script>

<div class="panel" role="dialog" aria-label={t.reader.settings}>
  <div class="tabs" role="tablist">
    {#each tabs as id (id)}
      <button role="tab" aria-selected={tab === id} onclick={() => (reader.settingsTab = id)}>{text.tabs[id]}</button>
    {/each}
  </div>

  <div class="content" role="tabpanel">
    {#if tab === 'text'}
      <section>
        <h3><label for="reader-font">{text.font}</label></h3>
        <select id="reader-font" class="field" value={s.font} onchange={(e) => settings.set({ font: e.currentTarget.value })}>
          <option value="">{text.fontBook}</option>
          <optgroup label={text.fontsMain}>
            {#each FONTS as font (font)}
              <option value={font} style:font-family={font}>{font}</option>
            {/each}
          </optgroup>
          {#if otherFonts.length}
            <optgroup label={text.fontsAll}>
              {#each otherFonts as font (font)}
                <option value={font}>{font}</option>
              {/each}
            </optgroup>
          {/if}
        </select>
      </section>

      <section class="row">
        <h3>{text.fontSize}</h3>
        <div class="stepper">
          <button class="icon-button" title={withKey(text.smaller, 'fontSmaller')} aria-label={text.smaller} onclick={() => step('fontSize', -1)}>
            <Minus size={14} />
          </button>
          <span class="value">{s.fontSize}</span>
          <button class="icon-button" title={withKey(text.larger, 'fontBigger')} aria-label={text.larger} onclick={() => step('fontSize', 1)}>
            <Plus size={14} />
          </button>
        </div>
      </section>

      <section class="row">
        <h3>{text.lineHeight}</h3>
        <div class="stepper">
          <button class="icon-button" aria-label={text.lineHeight + ' −'} onclick={() => step('lineHeight', -1)}>
            <Minus size={14} />
          </button>
          <span class="value">{s.lineHeight.toFixed(1)}</span>
          <button class="icon-button" aria-label={text.lineHeight + ' +'} onclick={() => step('lineHeight', 1)}>
            <Plus size={14} />
          </button>
        </div>
      </section>

      <section class="row">
        <h3 title={text.weightHint}>{text.weight}</h3>
        <div class="stepper">
          <button class="icon-button" aria-label={text.thinner} title={text.thinner} disabled={s.weight <= 0} onclick={() => step('weight', -1)}>
            <Minus size={14} />
          </button>
          <span class="value">{s.weight === 0 ? text.weightNormal : `+${s.weight}`}</span>
          <button class="icon-button" aria-label={text.thicker} title={text.thicker} disabled={s.weight >= LIMITS.weight.max} onclick={() => step('weight', 1)}>
            <Plus size={14} />
          </button>
        </div>
      </section>

      <section class="row">
        <h3><label for="reader-indent">{text.indent}</label></h3>
        <select id="reader-indent" class="field compact" value={s.indent === null ? '' : String(s.indent)} onchange={optional('indent')}>
          <option value="">{text.asInBook}</option>
          {#each INDENTS as value (value)}
            <option value={String(value)}>{value === 0 ? text.noIndent : text.em(decimal.format(value))}</option>
          {/each}
        </select>
      </section>

      <section class="row">
        <h3><label for="reader-spacing">{text.spacing}</label></h3>
        <select id="reader-spacing" class="field compact" value={s.spacing === null ? '' : String(s.spacing)} onchange={optional('spacing')}>
          <option value="">{text.asInBook}</option>
          {#each SPACINGS as value (value)}
            <option value={String(value)}>{value === 0 ? text.noSpacing : text.em(decimal.format(value))}</option>
          {/each}
        </select>
      </section>

      <section class="checks">
        <label><input type="checkbox" checked={s.justify} onchange={(e) => settings.set({ justify: e.currentTarget.checked })} /> {text.justify}</label>
        <label><input type="checkbox" checked={s.hyphenate} onchange={(e) => settings.set({ hyphenate: e.currentTarget.checked })} /> {text.hyphenate}</label>
      </section>
    {:else if tab === 'page'}
      {#if reader.fixedLayout}
        <section>
          <h3>{text.zoom}</h3>
          <div class="segmented">
            <button aria-pressed={s.zoom === 'fit-page'} onclick={() => settings.set({ zoom: 'fit-page' })}>{text.fitPage}</button>
            <button aria-pressed={s.zoom === 'fit-width'} onclick={() => settings.set({ zoom: 'fit-width' })}>{text.fitWidth}</button>
          </div>
        </section>
      {:else}
        <section>
          <h3><label for="reader-margin">{text.margin}</label></h3>
          <input id="reader-margin" type="range" {...LIMITS.margin} value={s.margin} oninput={slider('margin')} />
        </section>
        <section>
          <h3><label for="reader-margin-y">{text.marginY}</label></h3>
          <input id="reader-margin-y" type="range" {...LIMITS.marginY} value={s.marginY} oninput={slider('marginY')} />
        </section>
        <section>
          <h3><label for="reader-width">{text.maxWidth}</label></h3>
          <input id="reader-width" type="range" {...LIMITS.maxWidth} value={s.maxWidth} oninput={slider('maxWidth')} />
        </section>

        <section>
          <h3>{text.columns}</h3>
          <div class="segmented">
            <button aria-pressed={s.columns === 1} onclick={() => settings.set({ columns: 1 })}>{text.oneColumn}</button>
            <button aria-pressed={s.columns === 2} onclick={() => settings.set({ columns: 2 })}>{text.twoColumns}</button>
          </div>
        </section>

        <section>
          <h3>{text.flow}</h3>
          <div class="segmented">
            <button aria-pressed={s.flow === 'paginated'} onclick={() => settings.set({ flow: 'paginated' })}>{text.paginated}</button>
            <button aria-pressed={s.flow === 'scrolled'} onclick={() => settings.set({ flow: 'scrolled' })}>{text.scrolled}</button>
          </div>
        </section>
      {/if}

      {#if reader.fixedLayout || s.flow === 'paginated'}
        <section>
          <h3>{text.animation}</h3>
          <div class="segmented">
            {#each TURN_ANIMATIONS as kind (kind)}
              <button aria-pressed={s.animation === kind} onclick={() => settings.set({ animation: kind })}>{text.animations[kind]}</button>
            {/each}
          </div>
        </section>
        {#if s.animation !== 'none'}
          <section>
            <h3><label for="reader-animation-ms">{text.animationMs}</label></h3>
            <div class="with-value">
              <input id="reader-animation-ms" type="range" {...LIMITS.animationMs} value={s.animationMs} oninput={slider('animationMs')} />
              <span class="value">{text.ms(s.animationMs)}</span>
            </div>
          </section>
          <section>
            <h3>{text.animationEase}</h3>
            <div class="segmented">
              <button aria-pressed={s.animationEase === 'linear'} onclick={() => settings.set({ animationEase: 'linear' })}>{text.easeLinear}</button>
              <button aria-pressed={s.animationEase === 'ease'} onclick={() => settings.set({ animationEase: 'ease' })}>{text.easeOut}</button>
            </div>
          </section>
        {/if}
      {/if}

      <section class="checks">
        <label title={text.autoHideBarsHint}>
          <input type="checkbox" checked={s.autoHideBars} onchange={(e) => settings.set({ autoHideBars: e.currentTarget.checked })} />
          {text.autoHideBars}
        </label>
      </section>

      <section class="checks">
        <h3>{text.status}</h3>
        {#each STATUS_ITEMS as key (key)}
          <label>
            <input
              type="checkbox"
              checked={s.status[key]}
              onchange={(e) => settings.set({ status: { ...s.status, [key]: e.currentTarget.checked } as StatusItems })}
            />
            {text.statusItems[key]}
          </label>
        {/each}
      </section>
    {:else if tab === 'controls'}
      <section>
        <h3>{text.zones}</h3>
        <div class="zones">
          {#each s.zones as zone, i (i)}
            <select
              class="field zone"
              aria-label={text.zoneLabel(text.zoneNames[i])}
              title={text.zoneLabel(text.zoneNames[i])}
              value={zone}
              onchange={(e) => setZone(i, e.currentTarget.value as ZoneAction)}
            >
              {#each ZONE_ACTIONS as action (action)}
                <option value={action}>{text.actionsShort[action]}</option>
              {/each}
            </select>
          {/each}
        </div>
      </section>

      <section class="checks">
        <h3>{text.wheel}</h3>
        <label><input type="checkbox" checked={s.wheel} onchange={(e) => settings.set({ wheel: e.currentTarget.checked })} /> {text.wheelTurns}</label>
        <label>
          <input type="checkbox" checked={s.wheelInvert} disabled={!s.wheel} onchange={(e) => settings.set({ wheelInvert: e.currentTarget.checked })} />
          {text.wheelInvert}
        </label>
      </section>

      <section>
        <h3>{text.footnotes}</h3>
        <div class="segmented" title={text.footnotesHint}>
          <button aria-pressed={s.footnotes === 'popup'} onclick={() => settings.set({ footnotes: 'popup' })}>{text.footnotesPopup}</button>
          <button aria-pressed={s.footnotes === 'jump'} onclick={() => settings.set({ footnotes: 'jump' })}>{text.footnotesJump}</button>
        </div>
      </section>

      <section>
        <h3>{text.keys}</h3>
        {#if moved}
          <p class="note">{text.keyMoved(keyLabel(moved.combo), text.actions[moved.from])}</p>
        {/if}
        <ul class="keys">
          {#each ACTIONS as action (action)}
            <li>
              <span class="action">{text.actions[action]}</span>
              <span class="combos">
                {#each s.keys[action] as combo (combo)}
                  <button class="combo" title={text.removeKey} aria-label={text.removeKeyLabel(keyLabel(combo))} onclick={() => settings.removeKey(action, combo)}>
                    {keyLabel(combo)}<X size={11} />
                  </button>
                {/each}
                <button
                  class="combo add"
                  class:capturing={capturing === action}
                  title={text.addKeyHint}
                  aria-label={text.addKey(text.actions[action])}
                  onclick={() => (capturing === action ? stopCapture() : capture(action))}
                >
                  {capturing === action ? text.pressKey : '+'}
                </button>
              </span>
            </li>
          {/each}
        </ul>
      </section>
    {:else if tab === 'speech'}
      <section>
        <h3><label for="reader-voice">{text.voice(languageName)}</label></h3>
        {#if reader.speech.voices.length}
          <select id="reader-voice" class="field" value={voice?.voiceURI ?? ''} onchange={(e) => setVoice(e.currentTarget.value)}>
            {#if ownVoices.length}
              <optgroup label={text.voicesOwn}>
                {#each ownVoices as v (v.voiceURI)}
                  <option value={v.voiceURI}>{voiceName(v)}</option>
                {/each}
              </optgroup>
            {/if}
            {#if otherVoices.length}
              <optgroup label={text.voicesOther}>
                {#each otherVoices as v (v.voiceURI)}
                  <option value={v.voiceURI}>{voiceName(v)}</option>
                {/each}
              </optgroup>
            {/if}
          </select>
          {#if !ownVoices.length}
            <p class="note">{text.noVoiceForLang}</p>
          {/if}
        {:else}
          <p class="note">{text.voicesLoading}</p>
        {/if}
      </section>
      <section>
        <h3><label for="reader-rate">{text.rate}</label></h3>
        <div class="with-value">
          <input
            id="reader-rate"
            type="range"
            {...LIMITS.ttsRate}
            value={s.ttsRate}
            oninput={(e) => settings.set({ ttsRate: Number(e.currentTarget.value) })}
            onchange={() => reader.speech.refresh()}
          />
          <span class="value">{t.reader.speech.rate(s.ttsRate)}</span>
        </div>
      </section>
      <section>
        <h3><label for="reader-volume">{text.volume}</label></h3>
        <div class="with-value">
          <input
            id="reader-volume"
            type="range"
            {...LIMITS.ttsVolume}
            value={s.ttsVolume}
            oninput={(e) => settings.set({ ttsVolume: Number(e.currentTarget.value) })}
            onchange={() => reader.speech.refresh()}
          />
          <span class="value">{s.ttsVolume} %</span>
        </div>
      </section>
      <section>
        <button class="button" disabled={reader.speech.active} onclick={() => reader.speech.preview()}>{text.voiceTry}</button>
      </section>
    {:else}
      <section>
        <h3>{text.theme}</h3>
        <div class="segmented themes">
          {#each THEME_CHOICES as theme (theme)}
            <button class="swatch" style={swatch(theme)} aria-pressed={s.theme === theme} onclick={() => settings.set({ theme })}>
              {themeLabels[theme]}
            </button>
          {/each}
        </div>
      </section>

      {#if s.theme === 'custom'}
        <section class="colors">
          <label><input type="color" value={s.custom.background} oninput={(e) => setCustom('background', e.currentTarget.value)} /> {text.background}</label>
          <label><input type="color" value={s.custom.text} oninput={(e) => setCustom('text', e.currentTarget.value)} /> {text.textColor}</label>
          <label><input type="color" value={s.custom.link} oninput={(e) => setCustom('link', e.currentTarget.value)} /> {text.linkColor}</label>
          <p class="note" class:warn={ratio < 4.5}>
            {text.contrast(decimal.format(Math.round(ratio * 10) / 10))}{#if ratio < 4.5}{' — '}{text.lowContrast}{/if}
          </p>
        </section>
      {/if}

      <section>
        <h3><label for="reader-brightness">{text.brightness}</label></h3>
        <div class="with-value">
          <input id="reader-brightness" type="range" {...LIMITS.brightness} value={s.brightness} oninput={slider('brightness')} />
          <span class="value">{s.brightness} %</span>
        </div>
      </section>
    {/if}
  </div>

  <footer>
    <button class="button" title={text.resetHint} onclick={() => settings.reset(TAB_FIELDS[tab])}>{text.reset}</button>
    <button class="button" onclick={() => (reader.settingsOpen = false)}>{text.close}</button>
  </footer>
</div>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    width: 320px;
    max-height: calc(100vh - 100px);
    border: 1px solid var(--border-strong);
    border-radius: 10px;
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .tabs {
    display: flex;
    flex: none;
    gap: 2px;
    padding: 6px 8px 0;
    border-bottom: 1px solid var(--border);
  }

  .tabs button {
    flex: 1;
    padding: 6px 4px;
    border: none;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .tabs button:hover {
    color: var(--text);
  }

  .tabs button[aria-selected='true'] {
    border-bottom-color: var(--accent);
    color: var(--text);
    font-weight: 600;
  }

  .content {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-height: 0;
    overflow: auto;
    padding: 12px 14px;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  section.row {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  h3 {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
  }

  .field.compact {
    width: 140px;
  }

  .segmented {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .segmented button {
    flex: 1;
    min-height: 28px;
    padding: 0 8px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--surface);
    white-space: nowrap;
  }

  .segmented button:hover {
    filter: brightness(0.96);
  }

  .themes {
    display: grid;
    grid-template-columns: 1fr 1fr;
  }

  .segmented button[aria-pressed='true'] {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .stepper {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .stepper .icon-button {
    width: 28px;
    height: 28px;
    border-color: var(--border-strong);
  }

  .stepper .icon-button:disabled {
    opacity: 0.4;
  }

  .value {
    min-width: 44px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  input[type='range'] {
    width: 100%;
    accent-color: var(--accent);
  }

  .with-value {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .checks {
    gap: 8px;
  }

  .checks label,
  .colors label {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .checks input {
    accent-color: var(--accent);
  }

  .colors input[type='color'] {
    width: 36px;
    height: 24px;
    padding: 0 2px;
    border: 1px solid var(--border-strong);
    border-radius: 4px;
    background: var(--surface);
  }

  .note {
    font-size: 12px;
    color: var(--text-muted);
  }

  .zones {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 4px;
    padding: 6px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--book-bg);
  }

  .zone {
    min-width: 0;
    padding-inline: 4px;
    font-size: 12px;
  }

  .keys {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .keys li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 0;
    border-bottom: 1px solid var(--border);
  }

  .action {
    min-width: 0;
    font-size: 12px;
  }

  .combos {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 3px;
    max-width: 60%;
  }

  .combo {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    min-height: 22px;
    padding: 0 6px;
    border: 1px solid var(--border-strong);
    border-radius: 4px;
    background: var(--surface-alt, var(--surface));
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .combo:hover {
    border-color: var(--accent);
  }

  .combo.add {
    color: var(--text-muted);
  }

  .combo.capturing {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent);
    color: var(--text);
  }

  .note.warn {
    color: var(--icon-remove, #c0392b);
  }

  footer {
    display: flex;
    flex: none;
    justify-content: space-between;
    padding: 10px 14px;
    border-top: 1px solid var(--border);
  }
</style>
