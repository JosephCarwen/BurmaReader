<script lang="ts">
  import ArrowLeft from '@lucide/svelte/icons/arrow-left';
  import ArrowRight from '@lucide/svelte/icons/arrow-right';
  import BookmarkCheck from '@lucide/svelte/icons/bookmark-check';
  import BookmarkPlus from '@lucide/svelte/icons/bookmark-plus';
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import ChevronsDown from '@lucide/svelte/icons/chevrons-down';
  import ChevronsRight from '@lucide/svelte/icons/chevrons-right';
  import Headphones from '@lucide/svelte/icons/headphones';
  import Maximize from '@lucide/svelte/icons/maximize';
  import Minimize from '@lucide/svelte/icons/minimize';
  import PanelLeft from '@lucide/svelte/icons/panel-left';
  import SearchIcon from '@lucide/svelte/icons/search';
  import TypeIcon from '@lucide/svelte/icons/type';
  import { onMount, tick } from 'svelte';
  import type { TocItem } from '../../vendor/foliate-js/view.js';
  import ContextMenu from '../lib/components/ContextMenu.svelte';
  import { t } from '../lib/i18n';
  import BookmarkList from './BookmarkList.svelte';
  import HighlightList from './HighlightList.svelte';
  import DictionaryCard from './DictionaryCard.svelte';
  import FootnotePopup from './FootnotePopup.svelte';
  import HighlightPopup from './HighlightPopup.svelte';
  import AutoScrollBar from './AutoScrollBar.svelte';
  import ReadAloudBar from './ReadAloudBar.svelte';
  import StatusNotice from './StatusNotice.svelte';
  import { attachDocument, closeOverlays, onKey, onMouseUp, onViewClick, onWheel, togglePanel, withKey } from './input';
  import { readerApi } from './api';
  import ReaderSettings from './ReaderSettings.svelte';
  import SearchPanel from './SearchPanel.svelte';
  import { applyTheme, settings } from './settings.svelte';
  import { reader } from './state.svelte';
  import TocTree from './TocTree.svelte';

  const clockFormat = new Intl.DateTimeFormat(t.locale, { hour: '2-digit', minute: '2-digit' });
  /** Автопрокрутка (режим прокрутки) или автолистание (страницы, PDF, комиксы). */
  const autoSmooth = $derived(!reader.fixedLayout && settings.values.flow === 'scrolled');
  const autoTitle = $derived(autoSmooth ? t.reader.autoScroll.scroll : t.reader.autoScroll.turn);

  let host: HTMLDivElement;
  let hostWidth = $state(0);
  let panelEl = $state<HTMLElement>();
  /** Положение ползунка, пока его тянут (null — показывать текущее). */
  let dragging = $state<number | null>(null);

  onMount(() => {
    reader.onDocument = attachDocument;
    void reader.open(host);
  });

  // Настройки и тема применяются сразу (в том числе изменённые в другом окне),
  // число колонок — и при изменении ширины окна.
  $effect(() => {
    const values = settings.values;
    const colors = settings.colors;
    void hostWidth;
    if (!reader.loading) reader.applySettings(values, colors);
  });
  $effect(() => {
    applyTheme();
    if (!reader.loading) void readerApi.setLook(reader.look).catch(() => {});
  });

  const status = $derived(settings.values.status);
  const immersive = $derived(reader.immersive);
  /** Спрятанные панели видны: их показали, или открыто то, что в них (настройки, оглавление). */
  const barsShown = $derived(reader.barsShown || reader.settingsOpen || reader.panel !== null);
  const dim = $derived((100 - settings.values.brightness) / 100);
  const remaining = $derived(reader.remaining);
  let now = $state(new Date());
  $effect(() => {
    if (!status.clock) return;
    now = new Date();
    const timer = setInterval(() => (now = new Date()), 15_000);
    return () => clearInterval(timer);
  });

  const fraction = $derived(reader.location?.fraction ?? 0);
  const shown = $derived(dragging ?? fraction);
  const section = $derived(reader.location?.section);
  const chapter = $derived(reader.location?.tocItem?.label ?? '');
  const marked = $derived(reader.pageBookmarks.length > 0);
  const title = $derived(reader.info ? [reader.info.title, reader.info.authors.join(', ')].filter(Boolean).join(' — ') : '');

  /** Родители пунктов оглавления: текущая глава раскрыта до самого верха. */
  const parents = $derived.by(() => {
    const map = new Map<number, number>();
    const walk = (items: TocItem[], parent: number | null) => {
      for (const item of items) {
        if (parent !== null) map.set(item.id, parent);
        if (item.subitems) walk(item.subitems, item.id);
      }
    };
    walk(reader.toc, null);
    return map;
  });
  const currentToc = $derived(reader.location?.tocItem?.id ?? null);
  const tocPath = $derived.by(() => {
    const path = new Set<number>();
    for (let id = currentToc; id !== null && id !== undefined; id = parents.get(id) ?? null) path.add(id);
    return path;
  });

  $effect(() => {
    if (reader.panel === 'toc') {
      void tick().then(() => panelEl?.querySelector('.row.current')?.scrollIntoView({ block: 'center' }));
    }
  });

  $effect(() => {
    if (reader.info) document.title = title;
  });

  function selectToc(item: TocItem) {
    reader.goTo(item.href);
    reader.panel = null;
  }

  function onSlider(e: Event) {
    dragging = Number((e.currentTarget as HTMLInputElement).value) / 1000;
  }

  function onSliderDone(e: Event) {
    reader.goToFraction(Number((e.currentTarget as HTMLInputElement).value) / 1000);
    dragging = null;
  }

  function onMouseDown(e: MouseEvent) {
    const target = e.target as Element | null;
    closeOverlays(target, !!target?.closest?.('.book'));
  }
</script>

<svelte:window onkeydown={onKey} onmouseup={onMouseUp} onmousedown={onMouseDown} />

<div class="reader" class:immersive class:bars-shown={barsShown}>
  <header class="bar top">
    <div class="group">
      <button
        class="icon-button contents-toggle"
        title={withKey(t.reader.contents, 'toc')}
        aria-label={t.reader.contents}
        aria-pressed={reader.panel !== null}
        onclick={() => togglePanel(reader.panel ?? 'toc')}
      >
        <PanelLeft size={18} />
      </button>
      <button class="icon-button" title={withKey(t.reader.back, 'back')} aria-label={t.reader.back} disabled={!reader.canGoBack} onclick={reader.back}>
        <ArrowLeft size={18} />
      </button>
      <button
        class="icon-button"
        title={withKey(t.reader.forward, 'forward')}
        aria-label={t.reader.forward}
        disabled={!reader.canGoForward}
        onclick={reader.forward}
      >
        <ArrowRight size={18} />
      </button>
    </div>
    <div class="title" title={title}>{title}</div>
    <div class="group">
      <button
        class="icon-button"
        title={withKey(t.reader.speech.title, 'readAloud')}
        aria-label={t.reader.speech.title}
        aria-pressed={reader.speech.active}
        disabled={!reader.location || !reader.speech.available}
        onclick={(e) => {
          reader.speech.toggle();
          e.currentTarget.blur();
        }}
      >
        <Headphones size={18} />
      </button>
      <button
        class="icon-button"
        title={withKey(autoTitle, 'autoScroll')}
        aria-label={autoTitle}
        aria-pressed={reader.auto.active}
        disabled={!reader.location}
        onclick={(e) => {
          reader.auto.toggle();
          // Фокус на кнопке держит видимой спрятанную панель (:focus-within).
          e.currentTarget.blur();
        }}
      >
        {#if autoSmooth}<ChevronsDown size={18} />{:else}<ChevronsRight size={18} />{/if}
      </button>
      <button
        class="icon-button search-toggle"
        title={withKey(t.reader.search.title, 'search')}
        aria-label={t.reader.search.title}
        aria-pressed={reader.panel === 'search'}
        onclick={() => (reader.panel === 'search' ? (reader.panel = null) : reader.openSearch())}
      >
        <SearchIcon size={18} />
      </button>
      <button
        class="icon-button"
        class:marked
        title={withKey(marked ? t.reader.removeBookmark : t.reader.addBookmark, 'bookmark')}
        aria-label={marked ? t.reader.removeBookmark : t.reader.addBookmark}
        aria-pressed={marked}
        disabled={!reader.location}
        onclick={() => reader.toggleBookmark()}
      >
        {#if marked}<BookmarkCheck size={18} />{:else}<BookmarkPlus size={18} />{/if}
      </button>
      <span class="settings-anchor">
        <button
          class="icon-button"
          title={withKey(t.reader.settings, 'settings')}
          aria-label={t.reader.settings}
          aria-pressed={reader.settingsOpen}
          onclick={() => (reader.settingsOpen = !reader.settingsOpen)}
        >
          <TypeIcon size={18} />
        </button>
        {#if reader.settingsOpen}
          <div class="popover"><ReaderSettings /></div>
        {/if}
      </span>
      <button
        class="icon-button"
        title={withKey(reader.fullscreen ? t.reader.exitFullscreen : t.reader.fullscreen, 'fullscreen')}
        aria-label={reader.fullscreen ? t.reader.exitFullscreen : t.reader.fullscreen}
        onclick={() => reader.toggleFullscreen()}
      >
        {#if reader.fullscreen}<Minimize size={18} />{:else}<Maximize size={18} />{/if}
      </button>
    </div>
  </header>

  <main class="body">
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (клавиши обрабатываются на уровне окна) -->
    <!-- Заливка выделений: на светлой странице смешивается с текстом (буквы остаются чёрными), на тёмной — поверх. -->
    <div
      class="book"
      style:--overlayer-highlight-opacity={settings.colors.dark ? 0.4 : 0.45}
      style:--overlayer-highlight-blend-mode={settings.colors.dark ? 'normal' : 'multiply'}
      bind:this={host}
      bind:clientWidth={hostWidth}
      onwheel={onWheel}
      onclick={onViewClick}
    ></div>
    {#if dim > 0}
      <div class="dim" style:opacity={dim}></div>
    {/if}
    {#if reader.error}
      <div class="message">
        <h2>{t.reader.openFailed}</h2>
        <p class="muted">{reader.error}</p>
      </div>
    {/if}

    {#if reader.panel}
      <aside class="panel" bind:this={panelEl}>
        <div class="tabs" role="tablist">
          <button role="tab" aria-selected={reader.panel === 'toc'} onclick={() => (reader.panel = 'toc')}><span class="label">{t.reader.toc}</span></button>
          <button role="tab" aria-selected={reader.panel === 'bookmarks'} onclick={() => (reader.panel = 'bookmarks')}>
            <span class="label">{t.reader.bookmarks}</span>{#if reader.bookmarks.length}<span class="count">{reader.bookmarks.length}</span>{/if}
          </button>
          <button role="tab" aria-selected={reader.panel === 'highlights'} onclick={() => (reader.panel = 'highlights')}>
            <span class="label">{t.reader.highlights.title}</span>{#if reader.highlights.length}<span class="count">{reader.highlights.length}</span>{/if}
          </button>
          <button
            role="tab"
            class="search-tab"
            aria-selected={reader.panel === 'search'}
            title={withKey(t.reader.search.title, 'search')}
            aria-label={t.reader.search.title}
            onclick={() => reader.openSearch()}
          >
            <SearchIcon size={16} />
          </button>
        </div>
        <!-- Списки выделений и найденного прокручиваются сами (они виртуальные), а не вся панель. -->
        <div class="panel-body" class:fill={reader.panel === 'highlights' || reader.panel === 'search'}>
          {#if reader.panel === 'toc'}
            {#if reader.toc.length}
              <TocTree items={reader.toc} current={currentToc} path={tocPath} onselect={selectToc} />
            {:else}
              <p class="empty muted">{t.reader.noToc}</p>
            {/if}
          {:else if reader.panel === 'bookmarks'}
            <BookmarkList />
          {:else if reader.panel === 'highlights'}
            <HighlightList />
          {:else}
            <SearchPanel />
          {/if}
        </div>
      </aside>
    {/if}
    <HighlightPopup />
    <DictionaryCard />
    <FootnotePopup />
    <AutoScrollBar />
    <ReadAloudBar />
    <StatusNotice />
    {#if reader.menu}
      {#key reader.menu}
        <ContextMenu x={reader.menu.x} y={reader.menu.y} items={reader.menu.items} onclose={() => (reader.menu = null)} />
      {/key}
    {/if}
  </main>

  <footer class="bar bottom">
    <button class="icon-button" title={withKey(t.reader.prev, 'left')} aria-label={t.reader.prev} disabled={!reader.location} onclick={reader.goLeft}>
      <ChevronLeft size={18} />
    </button>
    {#if status.chapter}
      <span class="chapter" class:wide={!status.slider} title={chapter}>{chapter}</span>
    {/if}
    {#if status.slider}
      <input
        class="progress"
        type="range"
        min="0"
        max="1000"
        step="1"
        aria-label={t.reader.position}
        disabled={!reader.location}
        value={Math.round(shown * 1000)}
        oninput={onSlider}
        onchange={onSliderDone}
      />
    {:else}
      <span class="spacer"></span>
    {/if}
    <span class="status">
      {#if status.chapterTime && remaining && remaining.chapter !== null && reader.toc.length}
        <span title={t.reader.chapterLeftHint}>{t.reader.chapterLeft(t.reader.duration(remaining.chapter))}</span>
      {/if}
      {#if status.bookTime && remaining}
        <span title={t.reader.bookLeftHint}>{t.reader.bookLeft(t.reader.duration(remaining.book))}</span>
      {/if}
      {#if status.position}
        <span class="where">
          {#if reader.fixedLayout && section}
            {t.reader.pageOf(section.current + 1, section.total)}
          {:else}
            {t.reader.percent(shown)}
          {/if}
        </span>
      {/if}
      {#if status.clock}
        <span>{clockFormat.format(now)}</span>
      {/if}
    </span>
    <button class="icon-button" title={withKey(t.reader.next, 'right')} aria-label={t.reader.next} disabled={!reader.location} onclick={reader.goRight}>
      <ChevronRight size={18} />
    </button>
  </footer>
</div>

<style>
  .reader {
    position: relative;
    display: grid;
    grid-template-rows: auto minmax(0, 1fr) auto;
    height: 100%;
    background: var(--book-bg);
    color: var(--text);
  }

  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    padding: 4px 8px;
    background: var(--panel);
    z-index: 20;
  }

  .bar.top {
    border-bottom: 1px solid var(--border);
  }

  .bar.bottom {
    border-top: 1px solid var(--border);
  }

  .group {
    display: flex;
    flex: none;
    align-items: center;
    gap: 2px;
  }

  .icon-button {
    width: 30px;
    height: 30px;
  }

  .icon-button:disabled {
    opacity: 0.4;
  }

  .icon-button.marked {
    color: var(--accent);
  }

  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-align: center;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-muted);
  }

  .settings-anchor {
    position: relative;
  }

  .popover {
    position: absolute;
    top: calc(100% + 6px);
    right: -40px;
    z-index: 40;
  }

  .body {
    position: relative;
    min-height: 0;
    overflow: hidden;
  }

  .book {
    position: absolute;
    inset: 0;
    background: var(--book-bg);
  }

  .book :global(foliate-view) {
    display: block;
    width: 100%;
    height: 100%;
  }

  .message {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 24px;
    text-align: center;
  }

  .message h2 {
    font-size: 16px;
  }

  .panel {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 30;
    display: flex;
    flex-direction: column;
    width: min(360px, 85%);
    border-right: 1px solid var(--border-strong);
    background: var(--panel);
    box-shadow: var(--shadow);
  }

  .tabs {
    display: flex;
    flex: none;
    gap: 4px;
    padding: 8px 8px 0;
    border-bottom: 1px solid var(--border);
  }

  .tabs button {
    display: inline-flex;
    flex: 0 1 auto;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding: 6px 9px;
    border: none;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--text-muted);
  }

  .tabs button[aria-selected='true'] {
    border-bottom-color: var(--accent);
    color: var(--text);
  }

  .tabs .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tabs .search-tab {
    flex: none;
    margin-left: auto;
  }

  .count {
    flex: none;
    padding: 0 6px;
    border-radius: 9px;
    background: var(--chip-bg);
    font-size: 11px;
    line-height: 18px;
  }

  .panel-body {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 6px;
  }

  .panel-body.fill {
    display: flex;
    flex-direction: column;
    overflow: hidden;
    padding: 6px 0 0;
  }

  .empty {
    padding: 12px;
  }

  .chapter {
    flex: 0 1 auto;
    max-width: 30%;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-muted);
  }

  .progress {
    flex: 1;
    min-width: 60px;
    accent-color: var(--accent);
  }

  .chapter.wide {
    flex: 1;
    max-width: none;
  }

  .spacer {
    flex: 1;
  }

  .status {
    display: flex;
    flex: none;
    gap: 12px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    color: var(--text-muted);
  }

  .where {
    min-width: 44px;
    text-align: right;
  }

  /* Яркость страницы: затемнение поверх книги (панели и оглавление — над ним). */
  .dim {
    position: absolute;
    inset: 0;
    z-index: 10;
    background: #000;
    pointer-events: none;
  }

  /* Полный экран или «прятать панели»: панели поверх книги, видны при наведении у края. */
  .immersive {
    grid-template-rows: minmax(0, 1fr);
  }

  .immersive .body {
    grid-row: 1;
  }

  .immersive .bar {
    position: absolute;
    left: 0;
    right: 0;
    opacity: 0;
    transition: opacity 0.15s;
  }

  .immersive .bar.top {
    top: 0;
  }

  .immersive .bar.bottom {
    bottom: 0;
  }

  .immersive .bar:hover,
  .immersive .bar:focus-within,
  .immersive.bars-shown .bar {
    opacity: 1;
  }
</style>
