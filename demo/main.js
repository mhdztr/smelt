import init, { version, supported_formats, detect_format, convert } from './pkg/smelt_wasm.js';

const SAMPLES = {
  md: {
    name: 'release-notes.md',
    text: '# Fresh out the pot\n\nPure-Rust conversion running offline in **WebAssembly**.\n\n| Format | Engine |\n| --- | --- |\n| Markdown | wasm |\n| HTML | wasm |\n| CSV | wasm |\n| RTF | wasm |\n'
  },
  csv: {
    name: 'menu.csv',
    text: 'Format,Runtime,Offline\nMarkdown,wasm,yes\nHTML,wasm,yes\nCSV,wasm,yes\nTSV,wasm,yes\nRTF,wasm,yes\n'
  }
};

const QUIPS_BY_FMT = {
  md: 'ooh, crispy markdown.',
  html: 'fresh web markup.',
  csv: 'tidy grid.',
  tsv: 'neat tab columns.',
  rtf: 'classic rich text.',
  txt: 'plain and honest.'
};

const TEXT_FMTS = new Set(['html', 'md', 'txt', 'csv', 'tsv', 'rtf']);

const root = document.documentElement;
const themeBtn = document.getElementById('theme-toggle');
const crucible = document.getElementById('crucible');
const eyesNormal = document.getElementById('eyes-normal');
const eyesHappy = document.getElementById('eyes-happy');
const eyesError = document.getElementById('eyes-error');
const eyeLeft = document.getElementById('eye-left');
const eyeRight = document.getElementById('eye-right');
const quipEl = document.getElementById('quip');
const fileInput = document.getElementById('file-input');
const dropStage = document.getElementById('drop-stage');
const sourcePill = document.getElementById('source-pill');
const sourceBadge = document.getElementById('source-badge');
const sourceName = document.getElementById('source-name');
const sourceSize = document.getElementById('source-size');
const editorBox = document.getElementById('editor-box');
const inputText = document.getElementById('input-text');
const batchList = document.getElementById('batch-list');
const formatGrid = document.getElementById('format-grid');
const meltBtn = document.getElementById('melt-btn');
const errorBanner = document.getElementById('error-banner');
const resultCard = document.getElementById('result-card');
const resultStats = document.getElementById('result-stats');
const previewToggle = document.getElementById('preview-toggle');
const previewFrame = document.getElementById('preview-frame');
const previewCode = document.getElementById('preview-code');
const binaryNote = document.getElementById('binary-note');
const btnCopy = document.getElementById('btn-copy');
const btnDownload = document.getElementById('btn-download');

let targetFmt = 'html';
let loadedFiles = [];
let sourceExt = 'md';
let editMode = false;
let lastResult = null;
let previewMode = 'preview';
let wasmReady = false;

const prefersDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
const savedTheme = localStorage.getItem('smelt-theme');
function applyTheme(theme) {
  root.setAttribute('data-theme', theme);
  themeBtn.textContent = theme === 'dark' ? 'Paper' : 'Dark';
  localStorage.setItem('smelt-theme', theme);
}
applyTheme(savedTheme || (prefersDark ? 'dark' : 'light'));
themeBtn.addEventListener('click', () => {
  applyTheme(root.getAttribute('data-theme') === 'dark' ? 'light' : 'dark');
});

const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
if (!reduceMotion) {
  window.addEventListener('pointermove', (e) => {
    const rect = crucible.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    const dx = Math.max(-3.5, Math.min(3.5, (e.clientX - cx) / 90));
    const dy = Math.max(-2.5, Math.min(2.5, (e.clientY - cy) / 90));
    const t = `translate(${dx.toFixed(2)}px, ${dy.toFixed(2)}px)`;
    eyeLeft.style.transform = t;
    eyeRight.style.transform = t;
  }, { passive: true });
}

function setMood(kind, text) {
  crucible.classList.remove('hopping', 'pouring', 'done');
  eyesNormal.classList.add('hidden');
  eyesHappy.classList.add('hidden');
  eyesError.classList.add('hidden');
  quipEl.className = 'quip';
  if (kind === 'done') {
    crucible.classList.add('done');
    eyesHappy.classList.remove('hidden');
    quipEl.classList.add('ok');
  } else if (kind === 'err') {
    eyesError.classList.remove('hidden');
    quipEl.classList.add('err');
  } else if (kind === 'pouring') {
    crucible.classList.add('pouring');
    eyesNormal.classList.remove('hidden');
    quipEl.classList.add('busy');
  } else if (kind === 'hop') {
    crucible.classList.add('hopping');
    eyesNormal.classList.remove('hidden');
  } else {
    eyesNormal.classList.remove('hidden');
  }
  quipEl.textContent = text;
}

function humanSize(n) {
  if (n < 1000) return n + ' B';
  if (n < 1e6) return (n / 1000).toFixed(1) + ' KB';
  return (n / 1e6).toFixed(1) + ' MB';
}

function updateMeltLabel() {
  const upper = targetFmt.toUpperCase();
  if (!wasmReady) {
    meltBtn.textContent = 'Loading wasm...';
    meltBtn.disabled = true;
    return;
  }
  if (loadedFiles.length > 1) {
    meltBtn.textContent = `Melt ${loadedFiles.length} files to ${upper}`;
    meltBtn.disabled = false;
  } else if (loadedFiles.length === 1 || (editMode && inputText.value.trim().length > 0)) {
    meltBtn.textContent = `Melt to ${upper}`;
    meltBtn.disabled = false;
  } else {
    meltBtn.textContent = `Melt to ${upper}`;
    meltBtn.disabled = true;
  }
}

function buildFormatTiles(list) {
  formatGrid.innerHTML = '';
  list.forEach((ext) => {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'fmt-tile' + (ext === targetFmt ? ' active' : '');
    btn.textContent = ext.toUpperCase();
    btn.addEventListener('click', () => {
      targetFmt = ext;
      formatGrid.querySelectorAll('.fmt-tile').forEach((el) => el.classList.remove('active'));
      btn.classList.add('active');
      updateMeltLabel();
      setMood('idle', QUIPS_BY_FMT[ext] || `ready for ${ext}.`);
    });
    formatGrid.appendChild(btn);
  });
}

function hideError() { errorBanner.classList.add('hidden'); }
function showError(msg) {
  errorBanner.textContent = msg;
  errorBanner.classList.remove('hidden');
  setMood('err', 'too cold.');
}

async function ingestFiles(fileList) {
  hideError();
  resultCard.classList.add('hidden');
  const items = Array.from(fileList);
  if (!items.length) return;
  loadedFiles = [];
  for (const f of items) {
    loadedFiles.push({ name: f.name, bytes: new Uint8Array(await f.arrayBuffer()) });
  }
  editMode = false;
  editorBox.classList.add('hidden');
  dropStage.classList.add('hidden');

  if (loadedFiles.length === 1) {
    batchList.classList.add('hidden');
    const f = loadedFiles[0];
    sourceExt = wasmReady ? detect_format(f.bytes, f.name) : (f.name.split('.').pop() || 'txt');
    sourceBadge.textContent = sourceExt.toUpperCase();
    sourceName.textContent = f.name;
    sourceSize.textContent = humanSize(f.bytes.length);
    sourcePill.classList.remove('hidden');
    setMood('idle', QUIPS_BY_FMT[sourceExt] || 'ready to melt.');
  } else {
    sourcePill.classList.add('hidden');
    renderBatchQueue();
    batchList.classList.remove('hidden');
    setMood('idle', `${loadedFiles.length} files, feast time.`);
  }
  updateMeltLabel();
}

function renderBatchQueue(statuses = {}) {
  batchList.innerHTML = '';
  loadedFiles.forEach((f, idx) => {
    const row = document.createElement('div');
    const st = statuses[idx];
    row.className = 'batch-item' + (st ? ' ' + st.cls : '');
    const name = document.createElement('span');
    name.className = 'name';
    name.textContent = f.name;
    const meta = document.createElement('span');
    meta.className = 'meta';
    meta.textContent = st ? st.text : humanSize(f.bytes.length);
    row.append(name, meta);
    batchList.appendChild(row);
  });
}

function loadSample(key) {
  const sample = SAMPLES[key];
  if (!sample) return;
  const bytes = new TextEncoder().encode(sample.text);
  loadedFiles = [{ name: sample.name, bytes }];
  inputText.value = sample.text;
  sourceExt = key;
  editMode = true;
  dropStage.classList.add('hidden');
  batchList.classList.add('hidden');
  sourceBadge.textContent = key.toUpperCase();
  sourceName.textContent = sample.name;
  sourceSize.textContent = humanSize(bytes.length);
  sourcePill.classList.remove('hidden');
  editorBox.classList.remove('hidden');
  updateMeltLabel();
  if (wasmReady) runMelt();
}

function renderPreview() {
  if (!lastResult) return;
  previewFrame.classList.add('hidden');
  previewCode.classList.add('hidden');
  binaryNote.classList.add('hidden');
  previewToggle.classList.add('hidden');
  btnCopy.classList.add('hidden');

  if (TEXT_FMTS.has(lastResult.fmt)) {
    const text = new TextDecoder().decode(lastResult.bytes);
    btnCopy.classList.remove('hidden');
    if (lastResult.fmt === 'html') {
      previewToggle.classList.remove('hidden');
      if (previewMode === 'preview') {
        previewFrame.srcdoc = text;
        previewFrame.classList.remove('hidden');
      } else {
        previewCode.textContent = text;
        previewCode.classList.remove('hidden');
      }
    } else {
      previewCode.textContent = text;
      previewCode.classList.remove('hidden');
    }
  } else {
    binaryNote.textContent = `${lastResult.name} (${humanSize(lastResult.bytes.length)}) is ready to download.`;
    binaryNote.classList.remove('hidden');
  }
}

function triggerDownload(bytes, filename) {
  const blob = new Blob([bytes]);
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1500);
}

function convertOne(file) {
  const t0 = performance.now();
  const out = convert(file.bytes, null, targetFmt, file.name);
  const ms = Math.max(0, Math.round(performance.now() - t0));
  const base = file.name.replace(/\.[^/.]+$/, '') || 'converted';
  return { bytes: out, ms, name: `${base}.${targetFmt}`, fmt: targetFmt, srcSize: file.bytes.length };
}

function runMelt() {
  hideError();
  if (!wasmReady) return;
  if (!loadedFiles.length && editMode && inputText.value.trim()) {
    loadedFiles = [{ name: 'pasted-note.md', bytes: new TextEncoder().encode(inputText.value) }];
  }
  if (!loadedFiles.length) return;

  meltBtn.disabled = true;
  setMood('pouring', 'pouring...');

  try {
    if (loadedFiles.length === 1) {
      const out = convertOne(loadedFiles[0]);
      lastResult = out;
      resultStats.innerHTML = `${humanSize(out.srcSize)} -> <strong>${humanSize(out.bytes.length)}</strong> · ${out.ms} ms · wasm`;
      resultCard.classList.remove('hidden');
      renderPreview();
      setMood('done', `fresh out the pot. ${out.ms} ms`);
    } else {
      const statuses = {};
      let ok = 0;
      resultCard.classList.add('hidden');
      for (let i = 0; i < loadedFiles.length; i++) {
        try {
          const out = convertOne(loadedFiles[i]);
          statuses[i] = { cls: 'done', text: `${humanSize(out.bytes.length)} · ${out.ms} ms` };
          triggerDownload(out.bytes, out.name);
          ok++;
        } catch (err) {
          statuses[i] = { cls: 'err', text: String(err) };
        }
        renderBatchQueue(statuses);
      }
      if (ok === loadedFiles.length) {
        setMood('done', `${ok} freshly cast.`);
      } else {
        showError(`${loadedFiles.length - ok} of ${loadedFiles.length} conversions failed.`);
      }
    }
  } catch (err) {
    resultCard.classList.add('hidden');
    showError(String(err));
  } finally {
    updateMeltLabel();
  }
}

dropStage.addEventListener('click', (e) => {
  if (e.target.closest('button')) return;
  fileInput.click();
});
dropStage.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' || e.key === ' ') {
    e.preventDefault();
    fileInput.click();
  }
});
fileInput.addEventListener('change', (e) => ingestFiles(e.target.files));

['dragenter', 'dragover'].forEach((ev) => {
  dropStage.addEventListener(ev, (e) => {
    e.preventDefault();
    dropStage.classList.add('dragover');
    setMood('hop', 'ooo, drop it!');
  });
});
['dragleave', 'drop'].forEach((ev) => {
  dropStage.addEventListener(ev, (e) => {
    e.preventDefault();
    dropStage.classList.remove('dragover');
  });
});
dropStage.addEventListener('drop', (e) => {
  if (e.dataTransfer.files.length) ingestFiles(e.dataTransfer.files);
});

document.querySelectorAll('[data-sample]').forEach((btn) => {
  btn.addEventListener('click', () => loadSample(btn.getAttribute('data-sample')));
});

document.getElementById('btn-paste').addEventListener('click', () => {
  editMode = true;
  loadedFiles = [];
  dropStage.classList.add('hidden');
  batchList.classList.add('hidden');
  sourcePill.classList.remove('hidden');
  sourceBadge.textContent = 'TXT';
  sourceName.textContent = 'pasted-note.md';
  sourceSize.textContent = '0 B';
  editorBox.classList.remove('hidden');
  inputText.focus();
  setMood('idle', 'type or paste away.');
  updateMeltLabel();
});

document.getElementById('btn-edit').addEventListener('click', () => {
  if (editorBox.classList.contains('hidden')) {
    if (loadedFiles.length === 1) {
      inputText.value = new TextDecoder().decode(loadedFiles[0].bytes);
    }
    editMode = true;
    editorBox.classList.remove('hidden');
    inputText.focus();
  } else {
    editorBox.classList.add('hidden');
  }
});

document.getElementById('btn-change').addEventListener('click', () => {
  fileInput.value = '';
  fileInput.click();
});

inputText.addEventListener('input', () => {
  const bytes = new TextEncoder().encode(inputText.value);
  sourceSize.textContent = humanSize(bytes.length);
  if (loadedFiles.length <= 1) {
    const name = (loadedFiles[0] && loadedFiles[0].name) || 'pasted-note.md';
    loadedFiles = bytes.length ? [{ name, bytes }] : [];
  }
  updateMeltLabel();
});

previewToggle.querySelectorAll('button').forEach((btn) => {
  btn.addEventListener('click', () => {
    previewMode = btn.getAttribute('data-mode');
    previewToggle.querySelectorAll('button').forEach((b) => b.classList.remove('active'));
    btn.classList.add('active');
    renderPreview();
  });
});

meltBtn.addEventListener('click', runMelt);
btnDownload.addEventListener('click', () => {
  if (lastResult) triggerDownload(lastResult.bytes, lastResult.name);
});
btnCopy.addEventListener('click', async () => {
  if (!lastResult || !TEXT_FMTS.has(lastResult.fmt)) return;
  await navigator.clipboard.writeText(new TextDecoder().decode(lastResult.bytes));
  btnCopy.textContent = 'Copied';
  setTimeout(() => { btnCopy.textContent = 'Copy'; }, 1400);
});

async function boot() {
  try {
    await init();
    wasmReady = true;
    const exts = JSON.parse(supported_formats());
    const ordered = ['html', 'md', 'rtf', 'txt', 'csv', 'tsv'];
    const list = ordered.filter((f) => exts.includes(f)).concat(exts.filter((f) => !ordered.includes(f)));
    if (!list.includes(targetFmt) && list.length) targetFmt = list[0];
    buildFormatTiles(list);
    setMood('idle', `drop something in. (v${version()})`);
    updateMeltLabel();
  } catch (err) {
    showError(
      'Failed to load WASM package. Build with: ' +
      'wasm-pack build crates/smelt-wasm --target web --out-dir ../../demo/pkg --release'
    );
    updateMeltLabel();
  }
}

boot();
