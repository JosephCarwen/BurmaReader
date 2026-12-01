<script lang="ts">
  import Minus from '@lucide/svelte/icons/minus';
  import Plus from '@lucide/svelte/icons/plus';
  import { t } from '../lib/i18n';
  import { FONTS, LIMITS, settings, STATUS_ITEMS, type ReaderSettings, type StatusItems, type ThemeChoice } from './settings.svelte';
  import { reader } from './state.svelte';

  const s = $derived(settings.values);
  const text = t.reader.text;
  const themes: { value: ThemeChoice; label: string }[] = [
    { value: 'auto', label: text.themeAuto },
    { value: 'light', label: text.themeLight },
    { value: 'sepia', label: text.themeSepia },
    { value: 'dark', label: text.themeDark },
  ];

  function step(key: 'fontSize' | 'lineHeight', direction: 1 | -1) {
    const { min, max, step } = LIMITS[key];
    const value = Math.round((s[key] + direction * step) * 10) / 10;
    settings.set({ [key]: Math.min(max, Math.max(min, value)) });
  }

  function slider<K extends 'margin' | 'marginY' | 'maxWidth'>(key: K) {
    return (e: Event) => settings.set({ [key]: Number((e.currentTarget as HTMLInputElement).value) } as Partial<ReaderSettings>);
  }
</script>

<div class="panel" role="dialog" aria-label={t.reader.settings}>
  <section>
    <h3>{text.theme}</h3>
    <div class="segmented themes">
      {#each themes as theme (theme.value)}
        <button class="swatch {theme.value}" aria-pressed={s.theme === theme.value} onclick={() => settings.set({ theme: theme.value })}>
          {theme.label}
        </button>
      {/each}
    </div>
  </section>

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
      <h3><label for="reader-font">{text.font}</label></h3>
      <select id="reader-font" class="field" value={s.font} onchange={(e) => settings.set({ font: e.currentTarget.value })}>
        {#each FONTS as font (font)}
          <option value={font} style:font-family={font || null}>{font || text.fontBook}</option>
        {/each}
      </select>
    </section>

    <section class="row">
      <h3>{text.fontSize}</h3>
      <div class="stepper">
        <button class="icon-button" title={text.smaller} aria-label={text.smaller} onclick={() => step('fontSize', -1)}>
          <Minus size={14} />
        </button>
        <span class="value">{s.fontSize}</span>
        <button class="icon-button" title={text.larger} aria-label={text.larger} onclick={() => step('fontSize', 1)}>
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

    <section class="checks">
      <label><input type="checkbox" checked={s.justify} onchange={(e) => settings.set({ justify: e.currentTarget.checked })} /> {text.justify}</label>
      <label><input type="checkbox" checked={s.hyphenate} onchange={(e) => settings.set({ hyphenate: e.currentTarget.checked })} /> {text.hyphenate}</label>
    </section>
  {/if}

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

  <footer>
    <button class="button" onclick={() => settings.reset()}>{text.reset}</button>
    <button class="button" onclick={() => (reader.settingsOpen = false)}>{text.close}</button>
  </footer>
</div>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: 300px;
    max-height: calc(100vh - 100px);
    overflow: auto;
    padding: 14px;
    border: 1px solid var(--border-strong);
    border-radius: 10px;
    background: var(--surface);
    box-shadow: var(--shadow);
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
  }

  h3 {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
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
    background: var(--hover);
  }

  .themes {
    display: grid;
    grid-template-columns: 1fr 1fr;
  }

  .segmented button[aria-pressed='true'] {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .swatch.light {
    background: #ffffff;
    color: #1f1f1f;
  }

  .swatch.sepia {
    background: #f4ecd8;
    color: #4b3a2a;
  }

  .swatch.dark {
    background: #1b1c1f;
    color: #d6d6d6;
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

  .value {
    min-width: 34px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  input[type='range'] {
    width: 100%;
    accent-color: var(--accent);
  }

  .checks {
    gap: 8px;
  }

  .checks label {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .checks input {
    accent-color: var(--accent);
  }

  footer {
    display: flex;
    justify-content: space-between;
    padding-top: 4px;
  }
</style>
