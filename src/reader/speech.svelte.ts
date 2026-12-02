/**
 * Чтение вслух голосами Windows: Web Speech API в WebView2 (голоса SAPI и OneCore, события границ слов).
 * Текст читается по предложениям (Intl.Segmenter) от начала видимой страницы или от выделенного места;
 * читаемое предложение подсвечено (::highlight(burma-tts) в стилях страниц), страница листается вслед
 * за словом. Голос не ждёт отрисовки: раздел, которого нет на экране, берётся из createDocument (у PDF —
 * текст страницы из pdf.js), а страница догоняет голос листанием (засчитывается как чтение) или переходом.
 * Скрытое окно не листается (WebView2 тормозит в нём кадры; свёрнутое окно он скрытым не считает):
 * страница догоняет голос, когда окно снова видно.
 */
import type { Book } from '../../vendor/foliate-js/types';
import type { Location, View } from '../../vendor/foliate-js/view.js';
import { t } from '../lib/i18n';
import { docText, isSpace, searchable, TEXT_LAYER_EVENT, type TextChunks } from './search';
import { settings } from './settings.svelte';

/** Имя подсветки ::highlight() в стилях страниц (settings.svelte.ts, pdf.ts). */
const HIGHLIGHT = 'burma-tts';
/** Голоса Windows приходят не сразу (событие voiceschanged): ждать не дольше, мс. */
const VOICES_WAIT_MS = 2000;
/** Скорости голоса на выбор (1 — обычная). */
const RATES = [0.5, 0.6, 0.7, 0.8, 0.9, 1, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8, 2, 2.2, 2.5, 3];
/** Язык в описании книги, по которому голос не выбрать. */
const UNKNOWN_LANGS = new Set(['und', 'mul', 'mis', 'zxx']);
/** Самое длинное высказывание, знаков: длиннее (абзац без точек) — делится по пробелу. У Chromium предел — 32 767. */
const MAX_SENTENCE = 1000;
/** В предложении есть что читать: буква или цифра (не «* * *» и не одно тире). */
const SPEAKABLE = /[\p{L}\p{N}]/u;

type PageWindow = Window & typeof globalThis;

interface Host {
  readonly view: View | null;
  readonly location: Location | null;
  readonly fixedLayout: boolean;
  readonly auto: { stop(): void };
  turnPage(forward: boolean): Promise<unknown>;
  decode(position: string | null | undefined): string | null;
}

/** Место в книге: раздел и смещение в его тексте для голоса. */
interface Place {
  index: number;
  offset: number;
}

/** Предложение: начало и конец без пробелов по краям; next — где начинается следующее. */
interface Sentence {
  start: number;
  end: number;
  next: number;
}

/** Первичный тег языка: «ru» из «ru-RU». */
export function primaryLang(tag: unknown): string {
  return typeof tag === 'string' ? tag.trim().toLowerCase().split(/[-_]/)[0] : '';
}

/** Язык по письму текста — для книг без языка в описании (обычно PDF); null — букв слишком мало. */
function guessLang(text: string): string | null {
  const sample = text.slice(0, 3000);
  const count = (re: RegExp) => sample.match(re)?.length ?? 0;
  const kana = count(/[\p{Script=Hiragana}\p{Script=Katakana}]/gu);
  const scores: [string, number][] = [
    ['ru', count(/\p{Script=Cyrillic}/gu)],
    ['en', count(/\p{Script=Latin}/gu)],
    ['el', count(/\p{Script=Greek}/gu)],
    [kana > 0 ? 'ja' : 'zh', count(/\p{Script=Han}/gu) + kana],
    ['ko', count(/\p{Script=Hangul}/gu)],
    ['ar', count(/\p{Script=Arabic}/gu)],
    ['he', count(/\p{Script=Hebrew}/gu)],
  ];
  const [lang, score] = scores.reduce((best, next) => (next[1] > best[1] ? next : best));
  return score >= 20 ? lang : null;
}

const segmenters = new Map<string, Intl.Segmenter>();

function sentenceSegmenter(lang: string): Intl.Segmenter {
  let segmenter = segmenters.get(lang);
  if (!segmenter) {
    try {
      segmenter = new Intl.Segmenter(lang || undefined, { granularity: 'sentence' });
    } catch {
      segmenter = new Intl.Segmenter(undefined, { granularity: 'sentence' });
    }
    segmenters.set(lang, segmenter);
  }
  return segmenter;
}

/** Соседнее значение списка: больше (dir = 1) или меньше value. */
function nextValue(list: readonly number[], value: number, dir: 1 | -1): number {
  if (dir > 0) return list.find((v) => v > value + 1e-9) ?? list[list.length - 1];
  return list.findLast((v) => v < value - 1e-9) ?? list[0];
}

/** Текст раздела для голоса: куски через разделители (граница абзаца — перевод строки, <br> — пробел). */
class SpeechText {
  readonly text: string;
  readonly #starts: number[] = [];
  #segments: Intl.Segments | null = null;
  #byNode: Map<Node, number> | null = null;

  constructor(
    readonly index: number,
    chunks: TextChunks,
    /** Текстовые узлы кусков; у текста страницы PDF без её документа — null. */
    readonly nodes: Node[] | null = null,
    readonly doc: Document | null = null,
    /** Перед куском — граница абзаца (иначе разделитель — пробел). */
    blocks: boolean[] | null = null,
  ) {
    const parts: string[] = [];
    let length = 0;
    chunks.strs.forEach((str, i) => {
      if (i > 0 && chunks.gaps[i]) {
        parts.push(blocks?.[i] ? '\n' : ' ');
        length++;
      }
      this.#starts.push(length);
      parts.push(str);
      length += str.length;
    });
    this.text = parts.join('');
  }

  static of(index: number, root: Node, doc: Document): SpeechText {
    const text = docText(root);
    return new SpeechText(index, text, text.nodes, doc, text.blocks);
  }

  #segmentsOf(lang: string): Intl.Segments {
    return (this.#segments ??= sentenceSegmenter(lang).segment(this.text));
  }

  /** Предложение с места offset (с середины — с этого места); null — дальше читать нечего. */
  sentenceFrom(offset: number, lang: string): Sentence | null {
    const segments = this.#segmentsOf(lang);
    for (let at = Math.max(0, offset); at < this.text.length; ) {
      const segment = segments.containing(at);
      if (!segment) return null;
      const next = segment.index + segment.segment.length;
      const sentence = this.#trim(Math.max(at, segment.index), next);
      if (sentence) return sentence;
      at = next;
    }
    return null;
  }

  /** Предложение перед местом offset; null — раньше читать нечего. */
  sentenceBefore(offset: number, lang: string): Sentence | null {
    const segments = this.#segmentsOf(lang);
    for (let at = Math.min(offset, this.text.length) - 1; at >= 0; ) {
      const segment = segments.containing(at);
      if (!segment) return null;
      const sentence = this.#trim(segment.index, segment.index + segment.segment.length);
      if (sentence && sentence.start < offset) return sentence;
      at = segment.index - 1;
    }
    return null;
  }

  #trim(from: number, next: number): Sentence | null {
    const { text } = this;
    let start = from;
    let end = next;
    while (start < end && isSpace(text.charCodeAt(start))) start++;
    while (end > start && isSpace(text.charCodeAt(end - 1))) end--;
    if (end - start > MAX_SENTENCE) {
      const space = text.lastIndexOf(' ', start + MAX_SENTENCE);
      end = next = space > start ? space : start + MAX_SENTENCE;
    }
    return end > start && SPEAKABLE.test(text.slice(start, end)) ? { start, end, next } : null;
  }

  /** Место в документе для смещения в тексте (в разделителе — конец куска перед ним). */
  point(offset: number): [Node, number] | null {
    const nodes = this.nodes;
    if (!nodes?.length) return null;
    const starts = this.#starts;
    let lo = 0;
    let hi = starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid] <= offset) lo = mid;
      else hi = mid - 1;
    }
    const node = nodes[lo];
    return [node, Math.max(0, Math.min(offset - starts[lo], node.nodeValue?.length ?? 0))];
  }

  range(start: number, end: number): Range | null {
    const from = this.point(start);
    const to = this.point(end);
    if (!this.doc || !from || !to) return null;
    const range = this.doc.createRange();
    try {
      range.setStart(from[0], from[1]);
      range.setEnd(to[0], to[1]);
    } catch {
      return null;
    }
    return range;
  }

  /** Смещение в тексте для места в документе (у границы элемента — начало первого куска после неё). */
  offsetOf(node: Node, offset: number): number {
    const { nodes, doc } = this;
    if (!nodes?.length || !doc) return 0;
    this.#byNode ??= new Map(nodes.map((n, i) => [n, i]));
    const own = this.#byNode.get(node);
    if (own !== undefined) return this.#starts[own] + Math.min(offset, node.nodeValue?.length ?? 0);
    const probe = doc.createRange();
    try {
      probe.setStart(node, offset);
    } catch {
      return 0;
    }
    let lo = 0;
    let hi = nodes.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (probe.comparePoint(nodes[mid], 0) < 0) lo = mid + 1;
      else hi = mid;
    }
    return lo < nodes.length ? this.#starts[lo] : this.text.length;
  }
}

export class ReadAloud {
  /** Идёт чтение (или пауза). */
  active = $state(false);
  paused = $state(false);
  /** В книге есть текст (в комиксах нет). */
  available = $state(false);
  /** Голоса Windows (после loadVoices). */
  voices = $state.raw<SpeechSynthesisVoice[]>([]);
  /** Что не получилось: нет голосов, голос не прочитал текст. */
  error = $state<string | null>(null);
  /** Язык книги без языка в описании — по письму её текста. */
  #guessed = $state<string | null>(null);

  readonly #host: Host;
  #voicesReady: Promise<SpeechSynthesisVoice[]> | null = null;
  /** Разделы загруженных документов: foliate-fxl в getContents() их не отдаёт. */
  readonly #indexOf = new WeakMap<Document, number>();
  /** Текст показанных документов (у PDF — слоя текста). */
  readonly #shownTexts = new WeakMap<Document, SpeechText>();
  /** Читаемый раздел, предложение и слово (смещение в тексте раздела). */
  #text: SpeechText | null = null;
  #sentence: Sentence | null = null;
  #word = 0;
  /** Номер высказывания: события отменённых не учитываются. */
  #gen = 0;
  /** Ссылка на высказывание: без неё Chromium может собрать его раньше события end. */
  #utterance: SpeechSynthesisUtterance | null = null;
  /** Идёт своё листание или переход: relocate от него — не действие читателя. */
  #navigating = false;
  /** При прошлой проверке слово было на странице: дальше — листанием, иначе — переходом. */
  #onPage = false;
  #marked: { doc: Document; start: number; end: number } | null = null;

  constructor(host: Host) {
    this.#host = host;
    document.addEventListener('visibilitychange', () => {
      // Окно снова видно — страница догоняет голос.
      if (document.visibilityState === 'visible' && this.active && !this.paused) {
        this.#onPage = false;
        this.#follow();
      }
    });
    // Окно закрывают — голос замолкает сразу.
    window.addEventListener('pagehide', () => speechSynthesis.cancel());
  }

  /** Книга открыта: есть ли в ней текст для чтения. */
  opened(book: Book): void {
    this.available = searchable(book);
  }

  /** Загружен документ раздела. */
  attach(doc: Document, index: number): void {
    this.#indexOf.set(doc, index);
    // Слой текста PDF нарисован (заново — после смены масштаба): текст и подсветка — по нему.
    doc.addEventListener(TEXT_LAYER_EVENT, () => {
      this.#shownTexts.delete(doc);
      if (this.#marked?.doc === doc) this.#marked = null;
      this.#follow();
    });
  }

  /** Голоса Windows; список обновляется и позже (поставили новый голос). */
  loadVoices(): Promise<SpeechSynthesisVoice[]> {
    this.#voicesReady ??= new Promise((resolve) => {
      const read = () => {
        const voices = speechSynthesis.getVoices();
        if (voices.length) this.voices = voices;
        return voices.length > 0;
      };
      speechSynthesis.addEventListener('voiceschanged', () => {
        if (read()) resolve(this.voices);
      });
      if (read()) resolve(this.voices);
      else setTimeout(() => resolve(this.voices), VOICES_WAIT_MS);
    });
    return this.#voicesReady;
  }

  /** Язык книги (первичный тег); без него в описании — по письму текста, иначе язык программы. */
  get lang(): string {
    return this.#bookLang() ?? this.#guessed ?? primaryLang(t.locale);
  }

  #bookLang(): string | null {
    const language = this.#host.view?.book.metadata?.language;
    const lang = primaryLang(Array.isArray(language) ? language[0] : language);
    return /^[a-z]{2,8}$/.test(lang) && !UNKNOWN_LANGS.has(lang) ? lang : null;
  }

  #guess(text: SpeechText | null): void {
    if (this.#guessed === null && text && this.#bookLang() === null) this.#guessed = guessLang(text.text);
  }

  /** Вкладка «Голос» в настройках: голоса Windows и язык книги (по тексту на экране). */
  prepare(): void {
    void this.loadVoices();
    const index = this.#shownIndexes().find((i) => i >= 0);
    if (index !== undefined) this.#guess(this.#shown(index)?.text ?? null);
  }

  /** Голос для языка: выбранный в настройках, иначе голос Windows этого языка, иначе любой. */
  voiceFor(lang: string): SpeechSynthesisVoice | null {
    const voices = this.voices;
    const chosen = settings.values.ttsVoices[lang];
    const own = voices.filter((v) => primaryLang(v.lang) === lang);
    return (
      voices.find((v) => v.voiceURI === chosen) ??
      own.find((v) => v.default && v.localService) ??
      own.find((v) => v.localService) ??
      own[0] ??
      voices.find((v) => v.default) ??
      voices[0] ??
      null
    );
  }

  /** Кнопка наверху: запустить или остановить. */
  toggle(): void {
    if (this.active) this.stop();
    else void this.start();
  }

  /** Клавиша «Читать вслух»: запустить, а во время чтения — пауза и продолжение. */
  playPause(): void {
    if (!this.active) void this.start();
    else if (this.paused) this.resume();
    else this.pause();
  }

  /** С начала видимой страницы. */
  start(): Promise<void> {
    return this.#begin(() => this.#pagePlace());
  }

  /** С выделенного места (панель над выделением). */
  startAt(doc: Document, range: Range): Promise<void> {
    return this.#begin(() => {
      const index = this.#indexOf.get(doc);
      const shown = index === undefined ? null : this.#shown(index);
      if (index === undefined) return null;
      return { index, offset: shown ? shown.text.offsetOf(range.startContainer, range.startOffset) : 0 };
    });
  }

  /** С сохранённого выделения (позиция с приставкой версии разметки). */
  startAtCfi(position: string): Promise<void> {
    return this.#begin(() => {
      const view = this.#host.view;
      const cfi = this.#host.decode(position);
      if (!view || !cfi) return null;
      try {
        const resolved = view.resolveCFI(cfi);
        const shown = this.#shown(resolved.index);
        const anchor = shown ? resolved.anchor?.(shown.doc) : null;
        let offset = 0;
        if (shown && anchor && typeof anchor === 'object') {
          offset = 'startContainer' in anchor ? shown.text.offsetOf(anchor.startContainer, anchor.startOffset) : shown.text.offsetOf(anchor, 0);
        }
        return { index: resolved.index, offset };
      } catch {
        return null;
      }
    });
  }

  stop(): void {
    this.#gen++;
    speechSynthesis.cancel();
    this.#unmark();
    this.active = false;
    this.paused = false;
    this.#text = null;
    this.#sentence = null;
    this.#utterance = null;
  }

  /** Остановить и убрать сообщение (Esc, крестик панели). */
  close(): void {
    this.stop();
    this.error = null;
  }

  /** Пауза: голос останавливается, место (слово) запоминается. */
  pause(): void {
    if (!this.active || this.paused) return;
    this.#gen++;
    speechSynthesis.cancel();
    this.paused = true;
  }

  resume(): void {
    if (!this.active || !this.paused) return;
    this.paused = false;
    const sentence = this.#sentence;
    // Пока стояли, читатель ушёл с этого места — с начала видимой страницы.
    if (!sentence || (document.visibilityState === 'visible' && !this.#onScreen())) {
      const place = this.#pagePlace();
      if (place) void this.#readFrom(place);
      return;
    }
    this.#say(sentence, this.#word);
  }

  togglePause(): void {
    if (this.paused) this.resume();
    else this.pause();
  }

  /** Следующее предложение. */
  next(): void {
    if (!this.active || !this.#sentence) return;
    this.paused = false;
    this.#gen++;
    speechSynthesis.cancel();
    this.#continue();
  }

  /** Предыдущее предложение (в начале книги — это же сначала). */
  prev(): void {
    const text = this.#text;
    const sentence = this.#sentence;
    if (!this.active || !text || !sentence) return;
    this.paused = false;
    this.#onPage = false;
    void this.#readFrom({ index: text.index, offset: sentence.start }, true);
  }

  /** Быстрее (dir = 1) или медленнее. */
  changeRate(dir: 1 | -1): void {
    settings.set({ ttsRate: nextValue(RATES, settings.values.ttsRate, dir) });
    this.refresh();
  }

  /** Голос, скорость или громкость поменялись: читаемое — заново с текущего слова. */
  refresh(): void {
    if (!this.active || this.paused || !this.#sentence) return;
    this.#gen++;
    speechSynthesis.cancel();
    this.#say(this.#sentence, this.#word);
  }

  /** Образец голоса в настройках. */
  async preview(): Promise<void> {
    if (this.active) return;
    await this.loadVoices();
    speechSynthesis.cancel();
    this.#utterance = this.#utter(t.reader.speech.sample);
    speechSynthesis.speak(this.#utterance);
  }

  /** Новое место в книге: читатель перелистнул или перешёл сам — читать с начала видимой страницы. */
  relocated(location: Location): void {
    if (!this.active || this.paused || this.#navigating || !this.#text) return;
    if (document.visibilityState === 'hidden') return;
    // Перевёрстка (размер окна, шрифт): страница догоняет голос.
    if (location.reason === 'anchor') {
      this.#onPage = false;
      this.#follow();
      return;
    }
    if (this.#onScreen()) return;
    const place = this.#pagePlace();
    if (place) void this.#readFrom(place);
  }

  async #begin(where: () => Place | null): Promise<void> {
    if (!this.available) return;
    this.#host.auto.stop();
    this.error = null;
    await this.loadVoices();
    if (!this.voices.length) {
      this.error = t.reader.speech.noVoices;
      return;
    }
    const place = where();
    if (!place) return;
    this.active = true;
    this.paused = false;
    this.#onPage = false;
    this.#text = null;
    this.#sentence = null;
    await this.#readFrom(place);
  }

  #utter(text: string): SpeechSynthesisUtterance {
    const utterance = new SpeechSynthesisUtterance(text);
    const voice = this.voiceFor(this.lang);
    if (voice) utterance.voice = voice;
    utterance.lang = voice?.lang ?? this.lang;
    utterance.rate = settings.values.ttsRate;
    utterance.volume = settings.values.ttsVolume / 100;
    return utterance;
  }

  /** Читает предложение с места from (с середины — после паузы и смены голоса). */
  #say(sentence: Sentence, from: number): void {
    const text = this.#text;
    if (!text) return;
    const gen = ++this.#gen;
    this.#sentence = sentence;
    this.#word = from;
    const utterance = this.#utter(text.text.slice(from, sentence.end));
    utterance.onboundary = (e) => {
      if (gen !== this.#gen || e.name !== 'word') return;
      this.#word = from + e.charIndex;
      this.#follow();
    };
    utterance.onend = () => {
      if (gen === this.#gen) this.#continue();
    };
    utterance.onerror = (e) => {
      if (gen !== this.#gen || e.error === 'interrupted' || e.error === 'canceled') return;
      console.error('speech', e.error);
      this.stop();
      this.error = t.reader.speech.failed;
    };
    this.#utterance = utterance;
    this.#follow();
    speechSynthesis.speak(utterance);
  }

  #continue(): void {
    const text = this.#text;
    const sentence = this.#sentence;
    if (!this.active || this.paused || !text || !sentence) return;
    const next = text.sentenceFrom(sentence.next, this.lang);
    if (next) this.#say(next, next.start);
    else void this.#readFrom({ index: text.index + 1, offset: 0 });
  }

  /** Читать с места (backwards — предыдущее предложение); разделы без текста пропускаются. */
  async #readFrom(place: Place, backwards = false): Promise<void> {
    const gen = ++this.#gen;
    speechSynthesis.cancel();
    const count = this.#host.view?.book.sections.length ?? 0;
    for (let index = place.index; index >= 0 && index < count; index += backwards ? -1 : 1) {
      const text = this.#text?.index === index ? this.#text : await this.#load(index);
      if (gen !== this.#gen) return;
      const offset = index === place.index ? place.offset : backwards ? Infinity : 0;
      const sentence = backwards ? text?.sentenceBefore(offset, this.lang) : text?.sentenceFrom(offset, this.lang);
      if (text && sentence) {
        this.#guess(text);
        this.#text = text;
        this.#say(sentence, sentence.start);
        return;
      }
    }
    // Назад некуда — это предложение сначала; вперёд — книга дочитана (или читать было нечего).
    if (backwards && this.#sentence) {
      this.#say(this.#sentence, this.#sentence.start);
      return;
    }
    const nothing = this.#sentence === null;
    this.stop();
    if (nothing) this.error = t.reader.speech.noText;
  }

  /** Текст раздела: с экрана, иначе из документа раздела (у PDF — текст страницы). */
  async #load(index: number): Promise<SpeechText | null> {
    const shown = this.#shown(index);
    if (shown) return shown.text;
    const book = this.#host.view?.book;
    const section = book?.sections[index];
    if (!book || !section) return null;
    try {
      if (section.createDocument) {
        const doc = await section.createDocument();
        return doc.body ? SpeechText.of(index, doc.body, doc) : null;
      }
      if (book.pageText) return new SpeechText(index, await book.pageText(index));
    } catch (err) {
      console.error('speech section', index, err);
    }
    return null;
  }

  /** Раздел index на экране и его текст (у PDF — когда нарисован слой текста). */
  #shown(index: number): { doc: Document; text: SpeechText } | null {
    for (const { doc, index: own } of this.#host.view?.renderer.getContents() ?? []) {
      if (!doc || (own ?? this.#indexOf.get(doc)) !== index) continue;
      let text = this.#shownTexts.get(doc);
      if (!text) {
        const root = this.#host.fixedLayout ? doc.querySelector('.textLayer') : doc.body;
        if (!root?.firstChild) return null;
        text = SpeechText.of(index, root, doc);
        this.#shownTexts.set(doc, text);
      }
      return { doc, text };
    }
    return null;
  }

  #shownIndexes(): number[] {
    return (this.#host.view?.renderer.getContents() ?? []).map(({ doc, index }) => index ?? this.#indexOf.get(doc) ?? -1);
  }

  /** Начало видимой страницы (у разворота PDF — левой). */
  #pagePlace(): Place | null {
    const location = this.#host.location;
    if (!this.#host.view || !location) return null;
    const indexes = this.#shownIndexes().filter((i) => i >= 0);
    if (this.#host.fixedLayout) return { index: indexes.length ? Math.min(...indexes) : (location.section?.current ?? 0), offset: 0 };
    const index = indexes[0] ?? location.section?.current;
    if (index === undefined) return null;
    const shown = this.#shown(index);
    const range = location.range;
    const offset = shown && range && range.startContainer.ownerDocument === shown.doc ? shown.text.offsetOf(range.startContainer, range.startOffset) : 0;
    return { index, offset };
  }

  /** Место в тексте относительно видимой страницы: −1 раньше, 0 на ней, 1 дальше; null — не понять. */
  #where(shown: { doc: Document; text: SpeechText }, offset: number): number | null {
    const visible = this.#host.location?.range;
    const point = shown.text.point(offset);
    if (!visible || !point || visible.startContainer.ownerDocument !== shown.doc) return null;
    try {
      return visible.comparePoint(point[0], point[1]);
    } catch {
      return null;
    }
  }

  /** Читаемое слово на экране. */
  #onScreen(): boolean {
    const text = this.#text;
    const shown = text ? this.#shown(text.index) : null;
    if (!text || !shown || shown.text.text !== text.text) return false;
    return this.#host.fixedLayout || this.#where(shown, this.#word) === 0;
  }

  /** Страница вслед за голосом: подсветка предложения, листание к слову. */
  #follow(): void {
    const text = this.#text;
    const sentence = this.#sentence;
    if (!this.active || this.paused || this.#navigating || !text || !sentence) return;
    if (document.visibilityState === 'hidden') return;
    const shown = this.#shown(text.index);
    if (!shown) {
      void this.#navigate(text.index, this.#word);
      this.#onPage = false;
      return;
    }
    // Текст на экране другой (слой текста PDF разошёлся с текстом страницы) — без подсветки.
    if (shown.text.text !== text.text) return;
    this.#mark(shown.doc, shown.text, sentence);
    if (this.#host.fixedLayout) {
      this.#onPage = true;
      return;
    }
    const where = this.#where(shown, this.#word);
    if (where === null) return;
    if (where > 0 && this.#onPage) void this.#turn();
    else if (where !== 0) void this.#navigate(text.index, this.#word);
    this.#onPage = where === 0;
  }

  /** Слово ушло за край страницы: следующая страница (засчитывается как чтение). */
  async #turn(): Promise<void> {
    const before = this.#host.location?.cfi;
    this.#navigating = true;
    try {
      await this.#host.turnPage(true);
    } finally {
      this.#navigating = false;
    }
    if (this.#host.location?.cfi !== before) this.#follow();
  }

  /** К слову: дочитали раздел на экране — листанием, иначе переходом (без истории переходов). */
  async #navigate(index: number, offset: number): Promise<void> {
    const view = this.#host.view;
    if (!view) return;
    const before = this.#host.location?.cfi;
    const turn = this.#onPage && this.#shownIndexes().includes(index - 1);
    this.#navigating = true;
    try {
      if (turn) await this.#host.turnPage(true);
      else if (this.#host.fixedLayout) await view.renderer.goTo({ index });
      else await view.renderer.goTo({ index, anchor: (doc) => this.#anchorIn(doc, index, offset) });
    } catch (err) {
      console.error('speech navigate', err);
    } finally {
      this.#navigating = false;
    }
    if (this.#host.location?.cfi !== before) this.#follow();
  }

  #anchorIn(doc: Document, index: number, offset: number): Range | number {
    let text = this.#shownTexts.get(doc);
    if (!text && doc.body) {
      text = SpeechText.of(index, doc.body, doc);
      this.#shownTexts.set(doc, text);
    }
    return text?.range(offset, offset) ?? 0;
  }

  #mark(doc: Document, text: SpeechText, sentence: Sentence): void {
    const marked = this.#marked;
    if (marked?.doc === doc && marked.start === sentence.start && marked.end === sentence.end) return;
    this.#unmark();
    const range = text.range(sentence.start, sentence.end);
    const win = doc.defaultView as PageWindow | null;
    if (!range || !win?.CSS?.highlights) return;
    win.CSS.highlights.set(HIGHLIGHT, new win.Highlight(range));
    this.#marked = { doc, start: sentence.start, end: sentence.end };
  }

  #unmark(): void {
    const doc = this.#marked?.doc;
    (doc?.defaultView as PageWindow | null)?.CSS?.highlights?.delete(HIGHLIGHT);
    this.#marked = null;
  }
}
