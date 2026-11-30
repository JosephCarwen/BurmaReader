/** Команды панели инструментов и горячих клавиш. На этапе 1 большинство — заглушки. */
import { t } from './i18n';
import { library } from './state/library.svelte';
import { ui } from './state/ui.svelte';

const hasSelection = () => library.selected.size > 0;

export const actions = {
  add(): void {
    ui.notify(t.stub.add);
  },
  edit(): void {
    if (hasSelection()) ui.notify(t.stub.edit);
  },
  read(): void {
    if (hasSelection()) ui.notify(t.stub.read);
  },
  remove(): void {
    if (hasSelection()) ui.notify(t.stub.remove);
  },
  settings(): void {
    ui.settingsOpen = true;
  },
};
