<script lang="ts">
  import type { Book } from '../mock';

  let { book }: { book: Book } = $props();

  // Пока настоящих обложек нет, рисуем обложку-заглушку с цветом, зависящим от книги.
  const hue = $derived((book.id * 47) % 360);
  // Длинное слово не должно рваться посередине: уменьшаем шрифт под самое длинное слово.
  const longestWord = $derived(Math.max(...book.title.split(/\s+/).map((w) => w.length)));
  const titleSize = $derived(Math.min(11, 108 / longestWord));
</script>

<div class="cover" style:--hue={hue} style:--title-size="{titleSize}cqw" aria-hidden="true">
  <div class="frame">
    <div class="title">{book.title}</div>
    <div class="rule"></div>
    <div class="author">{book.authors[0]}</div>
  </div>
</div>

<style>
  .cover {
    position: relative;
    container-type: inline-size;
    width: 100%;
    aspect-ratio: 2 / 3;
    overflow: hidden;
    border-radius: 3px;
    background: linear-gradient(160deg, hsl(var(--hue) 42% 44%), hsl(calc(var(--hue) + 35) 48% 24%));
    color: #fff;
    box-shadow: 0 1px 4px rgb(0 0 0 / 0.3);
  }

  .frame {
    position: absolute;
    inset: 6cqw;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6cqw;
    padding: 8cqw 6cqw;
    border: 1px solid rgb(255 255 255 / 0.35);
    text-align: center;
  }

  .title {
    font-family: var(--font-cover);
    font-size: var(--title-size);
    font-weight: 600;
    line-height: 1.15;
    overflow-wrap: break-word;
  }

  .rule {
    width: 30cqw;
    height: 1px;
    background: rgb(255 255 255 / 0.5);
  }

  .author {
    font-size: 6.5cqw;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    opacity: 0.85;
  }
</style>
