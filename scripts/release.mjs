// Выпуск: установщик NSIS, подписанный ключом автора, и latest.json для автообновления
// (src-tauri/src/update.rs). Файлы кладутся в release/v<версия>/; их загружают в выпуск GitHub
// с тегом v<версия>: программа ищет .../releases/latest/download/latest.json.
//
// Ключ: TAURI_SIGNING_PRIVATE_KEY (путь к файлу или его содержимое), иначе
// %USERPROFILE%\.tauri\burmareader.key; пароль — TAURI_SIGNING_PRIVATE_KEY_PASSWORD.
// В репозиторий ключ не класть.
//
//   npm run release -- --notes "Что нового"
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

const REPO = 'JosephCarwen/BurmaReader';
const root = join(import.meta.dirname, '..');
const conf = JSON.parse(readFileSync(join(root, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const version = conf.version;
const notesAt = process.argv.indexOf('--notes');
const notes = notesAt > 0 ? (process.argv[notesAt + 1] ?? '') : '';

const env = { ...process.env };
if (!env.TAURI_SIGNING_PRIVATE_KEY) {
  const key = join(homedir(), '.tauri', 'burmareader.key');
  if (!existsSync(key)) {
    console.error('Нет ключа подписи: задайте TAURI_SIGNING_PRIVATE_KEY или положите ключ в ' + key);
    process.exit(1);
  }
  env.TAURI_SIGNING_PRIVATE_KEY = key;
}

const build = spawnSync('npx', ['tauri', 'build'], { cwd: root, env, stdio: 'inherit', shell: true });
if (build.status !== 0) process.exit(build.status ?? 1);

const nsis = join(root, 'src-tauri', 'target', 'release', 'bundle', 'nsis');
const exe = `${conf.productName}_${version}_x64-setup.exe`;
if (!existsSync(join(nsis, exe + '.sig'))) {
  console.error('Нет подписи ' + join(nsis, exe + '.sig'));
  process.exit(1);
}
const out = join(root, 'release', 'v' + version);
mkdirSync(out, { recursive: true });
copyFileSync(join(nsis, exe), join(out, exe));
const latest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: {
    'windows-x86_64': {
      signature: readFileSync(join(nsis, exe + '.sig'), 'utf8').trim(),
      url: `https://github.com/${REPO}/releases/download/v${version}/${encodeURIComponent(exe)}`,
    },
  },
};
writeFileSync(join(out, 'latest.json'), JSON.stringify(latest, null, 2) + '\n');
console.log(`
Готово: ${out}
Создайте выпуск с тегом v${version} на https://github.com/${REPO}/releases/new
и приложите оба файла: ${exe} и latest.json.`);
