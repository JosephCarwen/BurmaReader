import { defineConfig, mergeConfig } from 'vite';
import base from './vite.config';

/**
 * Окно читалки — отдельная сборка, тоже одним файлом скриптов: главное окно не тяжелеет
 * от foliate-js, а читалка не грузит код библиотеки. Собирается после главного окна в тот же dist.
 */
export default mergeConfig(
  base,
  defineConfig({
    build: {
      emptyOutDir: false,
      rolldownOptions: { input: 'reader.html' },
    },
  }),
);
