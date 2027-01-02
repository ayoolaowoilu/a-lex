const root = document.querySelector('#app');
const gif = n => `/static/gifs/${n}.gif`;
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

const THEME_STORAGE_KEY = 'alex_theme';
const systemThemeQuery = window.matchMedia('(prefers-color-scheme: dark)');
let themePreference = localStorage.getItem(THEME_STORAGE_KEY) || 'system';
let themeTransitionTimer;
function applyTheme(preference, persist = false) {
  themePreference = ['system', 'light', 'dark'].includes(preference) ? preference : 'system';
  const resolvedTheme = themePreference === 'system'
    ? (systemThemeQuery.matches ? 'dark' : 'light')
    : themePreference;
  const html = document.documentElement;
  if (html.dataset.theme && html.dataset.theme !== resolvedTheme) {
    html.classList.add('theme-changing');
    window.clearTimeout(themeTransitionTimer);
    themeTransitionTimer = window.setTimeout(() => html.classList.remove('theme-changing'), 240);
  }
  html.dataset.theme = resolvedTheme;
  html.dataset.themePreference = themePreference;
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', resolvedTheme === 'dark' ? '#11121A' : '#5B4DFF');
  if (persist) localStorage.setItem(THEME_STORAGE_KEY, themePreference);
}
applyTheme(themePreference);
const syncSystemTheme = () => {
  if (themePreference !== 'system') return;
  applyTheme('system');
  const note = document.querySelector('#theme-preference-note');
  if (note) note.textContent = `Saved on this device · System preference (${systemThemeQuery.matches ? 'dark' : 'light'} right now)`;
};
if (systemThemeQuery.addEventListener) systemThemeQuery.addEventListener('change', syncSystemTheme);
else systemThemeQuery.addListener(syncSystemTheme);

// ── Tactile feedback & helpers ──────────────────────────────────────────────
let hasUserGesture = false;
const haptic = (ms = 10) => {
  if (!hasUserGesture) return;
  try { navigator.vibrate?.(ms); } catch {}
};

// Subtle tactile haptics on interactive hover & press (site-wide)
let lastHoverEl = null;
document.addEventListener('pointerover', event => {
  const el = event.target.closest('a, button, .feature, .app-card, .launch-step');
  if (!el || el === lastHoverEl) return;
  lastHoverEl = el;
  haptic(4);
});
document.addEventListener('pointerdown', event => {
  hasUserGesture = true;
  const el = event.target.closest('a, button, .launch-step');
  if (el) haptic(10);
});

const spinnerSvg = '<span class="btn-spinner" aria-hidden="true"></span>';
function setBtnLoading(btn, loading) {
  if (!btn) return;
  if (loading) {
    if (!btn.dataset.origHtml) btn.dataset.origHtml = btn.innerHTML;
    btn.disabled = true;
    btn.classList.add('is-loading');
    btn.innerHTML = spinnerSvg;
  } else {
    btn.disabled = false;
    btn.classList.remove('is-loading');
    if (btn.dataset.origHtml) {
      btn.innerHTML = btn.dataset.origHtml;
      delete btn.dataset.origHtml;
    }
  }
}

function celebrate() {
  haptic([15, 40, 25]);
  const colors = ['#5B4DFF', '#8B82FF', '#29B179', '#FFC65B', '#FF7788'];
  for (let i = 0; i < 36; i++) {
    const piece = document.createElement('i');
    piece.className = 'confetti';
    piece.style.left = `${Math.random() * 100}vw`;
    piece.style.background = colors[i % colors.length];
    piece.style.animationDelay = `${Math.random() * 0.35}s`;
    piece.style.animationDuration = `${1.1 + Math.random() * 0.7}s`;
    document.body.append(piece);
    setTimeout(() => piece.remove(), 2200);
  }
}

// ── API client & centralized session state ──────────────────────────────────
const state = {
  user: undefined, // undefined = unknown, null = signed out, { id, email } = signed in
  apps: null,
  sidebarCollapsed: localStorage.getItem('alex_sidebar_collapsed') === 'true',
};

const api = async (path, options = {}) => {
  const res = await fetch(`/api${path}`, {
    credentials: 'same-origin',
    ...options,
    headers: {
      ...(options.body instanceof FormData ? {} : { 'Content-Type': 'application/json' }),
      ...(options.headers || {}),
    },
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    if (res.status === 401) state.user = null;
    const error = new Error(data.error || `Request failed (${res.status})`);
    error.status = res.status;
    error.category = data.category;
    error.settingsPath = typeof data.path === 'string' ? data.path : null;
    throw error;
  }
  return data;
};

async function waitForApiReady() {
  const deadline = Date.now() + 120_000;
  let pause = 1000;
  while (Date.now() < deadline) {
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 10_000);
    let response = null;
    try {
      response = await fetch('/api/health', {
        cache: 'no-store',
        credentials: 'omit',
        signal: controller.signal,
      });
    } catch (error) {
      if (!(error instanceof TypeError) && error?.name !== 'AbortError') throw error;
    } finally {
      window.clearTimeout(timeout);
    }
    if (response?.ok) return;
    if (response && response.status < 500 && response.status !== 429) {
      throw new Error(`A-LEX health check failed (${response.status}).`);
    }
    if (Date.now() + pause >= deadline) break;
    await new Promise(resolve => window.setTimeout(resolve, pause));
    pause = Math.min(pause * 2, 5000);
  }
  throw new Error('Could not connect to A-LEX. Check your internet connection and try again.');
}

const post = (path, body = {}) => api(path, { method: 'POST', body: body instanceof FormData ? body : JSON.stringify(body) });

function settingsError(message, path) {
  const error = new Error(message);
  error.category = 'settings';
  error.settingsPath = path;
  return error;
}

function settingsPathTarget(path) {
  const parts = String(path || '').split('/').filter(Boolean);
  const tabs = {
    splash: 'Splash',
    onboarding: 'Onboarding',
    onboarding_settings: 'Onboarding',
    notifications: 'Notifications',
    offline: 'Offline',
    icon: 'Icon',
  };
  const tab = tabs[parts[0]];
  return tab ? { tab, parts } : null;
}

function highlightSettingsPath(path) {
  const target = settingsPathTarget(path);
  if (!target) return false;
  const [section, index, fieldName] = target.parts;
  let field = null;
  if (section === 'onboarding' && /^\d+$/.test(index || '') && fieldName) {
    const slide = document.querySelectorAll('#slides .slide-editor')[Number(index)];
    field = [...(slide?.querySelectorAll('[name]') || [])].find(candidate => candidate.name === fieldName);
  } else if (section === 'splash') {
    const ids = {
      image: 'splash-image-enabled',
      image_source: 'splash-source',
      show_site_icon: 'splash-show-icon',
      show_text: 'splash-show-text',
      duration: 'duration',
    };
    field = document.getElementById(ids[index] || '');
  } else {
    const fieldName = target.parts[target.parts.length - 1];
    const aliases = { site_zip: 'site' };
    const inputName = aliases[fieldName] || fieldName;
    field = [...document.querySelectorAll('[name]')].find(candidate => candidate.name === inputName);
    if (!field && section === 'offline' && fieldName === 'source') field = document.querySelector('#offline-state');
  }
  if (!field) return false;
  document.querySelectorAll('.setting-error-highlight').forEach(element => element.classList.remove('setting-error-highlight'));
  document.querySelectorAll('[aria-invalid="true"]').forEach(element => element.removeAttribute('aria-invalid'));
  const highlight = field.closest('.field, .slide-image-picker') || field;
  highlight.classList.add('setting-error-highlight');
  field.setAttribute('aria-invalid', 'true');
  field.scrollIntoView({ behavior: 'smooth', block: 'center' });
  if (field.type !== 'file' && typeof field.focus === 'function') field.focus({ preventScroll: true });
  const clear = () => {
    highlight.classList.remove('setting-error-highlight');
    field.removeAttribute('aria-invalid');
    const url = new URL(location.href);
    if (url.searchParams.get('field') === path) {
      url.searchParams.delete('field');
      url.searchParams.delete('settingsError');
      history.replaceState(null, '', url.pathname + url.search);
    }
  };
  field.addEventListener('input', clear, { once: true });
  field.addEventListener('change', clear, { once: true });
  return true;
}

function showSettingsNotification(error, appId, fallbackTab) {
  const target = settingsPathTarget(error.settingsPath) || { tab: fallbackTab };
  if (error.settingsPath && new URLSearchParams(location.search).get('tab') === target.tab) {
    highlightSettingsPath(error.settingsPath);
  }
  document.querySelector('.settings-toast')?.remove();
  const toast = document.createElement('div');
  toast.className = 'settings-toast';
  toast.setAttribute('role', 'alert');
  toast.setAttribute('aria-live', 'assertive');
  const title = document.createElement('strong');
  title.textContent = error.settingsPath ? 'Settings need attention' : 'Could not save settings';
  const message = document.createElement('span');
  message.textContent = error.message || 'Check this setting and try again.';
  const action = document.createElement('button');
  action.type = 'button';
  action.textContent = error.settingsPath ? 'Open field' : 'Open settings';
  action.addEventListener('click', async () => {
    const currentTab = new URLSearchParams(location.search).get('tab') || 'Overview';
    if (location.pathname === `/app/${encodeURIComponent(appId)}` && currentTab === target.tab && error.settingsPath) {
      highlightSettingsPath(error.settingsPath);
      toast.remove();
    } else {
      const url = new URL(`/app/${encodeURIComponent(appId)}`, location.origin);
      url.searchParams.set('tab', target.tab);
      if (error.settingsPath) {
        url.searchParams.set('field', error.settingsPath);
        url.searchParams.set('settingsError', error.message || 'Review the highlighted setting.');
      }
      await navigate(url.pathname + url.search);
      showSettingsNotification(error, appId, target.tab);
    }
  });
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'settings-toast-close';
  close.setAttribute('aria-label', 'Dismiss notification');
  close.textContent = '×';
  close.addEventListener('click', () => toast.remove());
  toast.append(title, message, action, close);
  document.body.append(toast);
  setTimeout(() => toast.remove(), 10000);
}

async function ensureSession(force = false) {
  if (!force && state.user !== undefined) return state.user;
  try {
    state.user = await api('/me');
  } catch {
    state.user = null;
  }
  return state.user;
}

// ── Unsaved-changes (dirty) guard ───────────────────────────────────────────
let isDirty = false;
function markDirty(saveBtn) {
  if (!isDirty) haptic(8);
  isDirty = true;
  if (saveBtn) saveBtn.classList.add('is-dirty');
}
function clearDirty(saveBtn) {
  isDirty = false;
  if (saveBtn) saveBtn.classList.remove('is-dirty');
  else document.querySelectorAll('.is-dirty').forEach(b => b.classList.remove('is-dirty'));
}
async function confirmDiscardIfDirty() {
  if (!isDirty) return true;
  const ok = await confirmDialog({
    title: 'Discard unsaved changes?',
    message: 'You have unsaved edits on this page. Leave without saving?',
    confirmLabel: 'Discard changes',
    danger: true,
  });
  if (ok) clearDirty();
  return ok;
}
window.addEventListener('beforeunload', event => {
  if (!isDirty) return;
  event.preventDefault();
  event.returnValue = '';
});

async function signOut() {
  if (!(await confirmDiscardIfDirty())) return;
  haptic(12);
  try { await post('/logout'); } catch {}
  state.user = null;
  state.apps = null;
  navigate('/', { replace: true });
}

// ── SPA Router (no full-page reloads, proper history + auth guards) ─────────
async function navigate(to, { replace = false, force = false } = {}) {
  const target = new URL(to, location.origin);
  if (target.origin !== location.origin) {
    location.href = target.href;
    return;
  }
  const nextUrl = target.pathname + target.search + target.hash;
  const currUrl = location.pathname + location.search + location.hash;
  if (!force && nextUrl !== currUrl && !(await confirmDiscardIfDirty())) return;
  if (nextUrl !== currUrl) {
    history[replace ? 'replaceState' : 'pushState'](null, '', nextUrl);
  }
  window.scrollTo({ top: 0, behavior: 'instant' });
  route();
}

window.addEventListener('popstate', () => route());

document.addEventListener('click', event => {
  const link = event.target.closest('a[href]');
  if (!link || event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || link.target === '_blank' || link.hasAttribute('download')) return;
  const target = new URL(link.href, location.href);
  if (target.origin !== location.origin || target.pathname.startsWith('/api/')) return;
  event.preventDefault();
  haptic(6);
  if (target.pathname === '/dashboard' && target.searchParams.has('new') && location.pathname === '/dashboard') {
    document.querySelector('.layout')?.classList.remove('mobile-nav-open');
    showNewApp();
    return;
  }
  navigate(target.pathname + target.search + target.hash);
});

// ── Global keyboard shortcuts (Escape closes modals, Cmd/Ctrl+K Quick Search)
document.addEventListener('keydown', event => {
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
    if (state.user) {
      event.preventDefault();
      openQuickSearch();
    }
  } else if (event.key === '/' && location.pathname === '/docs' && !event.target.closest('input, textarea, [contenteditable="true"]')) {
    const docsSearch = document.querySelector('#docs-search-input');
    if (docsSearch) {
      event.preventDefault();
      docsSearch.focus();
    }
  } else if (event.key === 'Escape') {
    const topModal = [...document.querySelectorAll('.modal-backdrop')].pop();
    if (topModal) {
      topModal.remove();
      if (topModal._returnFocus?.isConnected) topModal._returnFocus.focus();
    }
  }
});

// ── Reusable Confirmation Dialog ────────────────────────────────────────────
function confirmDialog({ title, message, confirmLabel = 'Confirm', danger = true }) {
  return new Promise(resolve => {
    const modal = document.createElement('div');
    modal.className = 'modal-backdrop';
    modal.innerHTML = `
      <div class="panel modal confirm-modal" role="alertdialog" aria-modal="true" aria-labelledby="confirm-title">
        <h2 id="confirm-title">${esc(title)}</h2>
        <p>${esc(message)}</p>
        <div class="confirm-actions">
          <button type="button" class="secondary" data-choice="cancel">Cancel</button>
          <button type="button" class="${danger ? 'danger' : ''}" data-choice="ok">${esc(confirmLabel)}</button>
        </div>
      </div>`;
    const finish = value => { modal.remove(); resolve(value); };
    modal.addEventListener('click', e => {
      if (e.target === modal) finish(false);
      const btn = e.target.closest('[data-choice]');
      if (btn) { haptic(10); finish(btn.dataset.choice === 'ok'); }
    });
    document.body.append(modal);
    modal.querySelector('[data-choice="ok"]').focus();
  });
}

// ── Crisp UI SVG Icons ──────────────────────────────────────────────────────
const icons = {
  apps: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></svg>',
  book: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2Z"/></svg>',
  plus: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>',
  terminal: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/></svg>',
  compass: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><polygon points="16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76"/></svg>',
  settings: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>',
  sidebarToggle: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="3"/><line x1="9" y1="4" x2="9" y2="20"/><polyline class="sb-chev" points="15 9 12 12 15 15"/></svg>',
  logout: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" y1="12" x2="9" y2="12"/></svg>',
  search: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><line x1="20" y1="20" x2="16.65" y2="16.65"/></svg>',
  copy: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>',
  check: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>',
  close: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>',
  shieldAlert: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/><line x1="12" y1="8" x2="12" y2="12"/><line x1="12" y1="16" x2="12.01" y2="16"/></svg>',
  phone: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="2" width="14" height="20" rx="2.5"/><line x1="12" y1="18" x2="12.01" y2="18"/></svg>',
  sparkles: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l1.9 5.8L20 10.7l-6.1 1.9L12 18.5l-1.9-5.9L4 10.7l6.1-1.9z"/></svg>',
};

const docsSections = [
  {
    id: 'getting-started',
    category: 'START HERE',
    title: 'Choose a platform and build',
    summary: 'Prerequisites, platform selection, first-build behavior, and the core CLI commands.',
    keywords: 'android ios apk ipa app id verification login alex build platform project only',
    content: `
      <p class="docs-lead">A-LEX wraps a verified website in a native Android or iOS app. Choose the target explicitly so the command produces the artifact you expect.</p>
      <div class="docs-code-grid">
        <div><span class="docs-label">Android · signed APK</span><pre><code>alex build --platform android --app-id "&lt;APP_ID&gt;"</code></pre></div>
        <div><span class="docs-label">iOS · Xcode project or IPA</span><pre><code>alex build --platform ios --app-id "&lt;APP_ID&gt;"</code></pre></div>
      </div>
      <p>For an optional Android smoke test after building, add <code>--emulator</code> (or <code>--view</code>) to install and open the APK on an available Android emulator. If no emulator is set up, the APK still builds; install Android Emulator and create an AVD through Android Studio to use this option.</p>
      <h3>Before your first build</h3>
      <ol>
        <li>Sign in with <code>alex login</code> (or create an account with <code>alex register</code>).</li>
        <li>Create the app and publish its ownership-verification file at the root of your website.</li>
        <li>Run <code>alex verify --app-id "&lt;APP_ID&gt;"</code>, then build with the same app ID.</li>
      </ol>
      <p>Find IDs with <code>alex apps</code>. If <code>--platform</code> is omitted, Android is selected. Android's first build downloads the required local toolchain and may pause for you to review the Android SDK license. Later builds reuse the cached tools.</p>
      <div class="docs-callout"><strong>Build location</strong><span>Builds and signing happen on your computer. The shared A-LEX server provides app metadata and configuration; it does not compile or store your APK/IPA.</span></div>
      <h3>Useful commands</h3>
      <div class="docs-command-list">
        <code>alex --web</code><span>Open the local dashboard.</span>
        <code>alex docs</code><span>Open this guide without signing in.</span>
        <code>alex build --help</code><span>See platform, output, project-only, and emulator-test options.</span>
      </div>`,
  },
  {
    id: 'android-toolchain',
    category: 'ANDROID',
    title: 'Android build tools explained',
    summary: 'What A-LEX installs, what Gradle does, SDK/API levels, plugins, and app libraries.',
    keywords: 'android apk rust cargo jdk java 17 gradle 8.9 sdk platform 35 build tools 35.0.0 android cli command line tools adb aapt2 d8 zipalign apksigner kotlin 2.0.21 AGP 8.7.3 androidx core appcompat viewpager material firebase messaging lottie compileSdk targetSdk minSdk signing keytool',
    content: `
      <p class="docs-lead">The Rust-based A-LEX CLI prepares the Android project, checks/downloads the local toolchain, invokes Gradle, signs the release APK, verifies its signature, and copies the result to your requested output path. Rust is the CLI's implementation language; it is not an Android SDK download or a language you need to install when using a prebuilt A-LEX release.</p>
      <h3>Host tools installed or used</h3>
      <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Tool</th><th>Version / component</th><th>What it does</th></tr></thead><tbody>
        <tr><td>JDK</td><td>17 (Eclipse Temurin/Adoptium)</td><td>Runs Gradle and provides <code>keytool</code> for a local release-signing keystore. Java and Kotlin bytecode targets are both 17.</td></tr>
        <tr><td>Gradle</td><td>8.9</td><td>Runs the generated build scripts and the <code>assembleRelease</code> task through the Gradle wrapper.</td></tr>
        <tr><td>Android SDK platform</td><td>35</td><td>Android API definitions used to compile the app (<code>compileSdk</code>).</td></tr>
        <tr><td>Android build-tools</td><td>35.0.0</td><td>Android packaging/signing utilities, including AAPT2, D8, zipalign, and apksigner.</td></tr>
        <tr><td>Platform-tools</td><td>Current installed package</td><td>Android platform utilities; installed alongside the required SDK platform and build-tools.</td></tr>
        <tr><td>Android command-line tools</td><td>Latest official repository package</td><td>Installs SDK components and requests license acceptance. A-LEX prefers <code>android sdk install</code>; it can fall back to <code>sdkmanager</code> when the new Android CLI is unavailable.</td></tr>
        <tr><td>Android Gradle Plugin</td><td>8.7.3</td><td>Connects Android project configuration and packaging tasks to Gradle.</td></tr>
        <tr><td>Kotlin Android plugin</td><td>2.0.21</td><td>Compiles the generated Kotlin Android code.</td></tr>
      </tbody></table></div>
      <h3>SDK levels are different settings</h3>
      <div class="docs-level-grid">
        <div><b>compileSdk 35</b><span>Available APIs for compiling. It must meet the newest library's requirement.</span></div>
        <div><b>targetSdk 34</b><span>Runtime behavior level the app declares for Android.</span></div>
        <div><b>minSdk 23</b><span>Oldest Android API level the generated app supports.</span></div>
      </div>
      <h3>Libraries packaged into the Android app</h3>
      <p>These are app dependencies, not separate computer installations:</p>
      <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Library</th><th>Version</th><th>Role</th></tr></thead><tbody>
        <tr><td>AndroidX Core KTX</td><td>1.15.0</td><td>Android and Kotlin platform helpers.</td></tr>
        <tr><td>AndroidX AppCompat</td><td>1.7.0</td><td>Compatibility UI components.</td></tr>
        <tr><td>AndroidX ViewPager2</td><td>1.1.0</td><td>Onboarding slide paging.</td></tr>
        <tr><td>Material Components</td><td>1.12.0</td><td>Material design widgets and styling.</td></tr>
        <tr><td>Firebase Messaging</td><td>24.1.0</td><td>Push messaging when Firebase is configured.</td></tr>
        <tr><td>Lottie Android</td><td>6.6.2</td><td>Animated splash-screen support.</td></tr>
      </tbody></table></div>
      <h3>Downloads, licenses, and cached files</h3>
      <p>On the first APK build, A-LEX obtains JDK 17, Gradle 8.9, Android command-line tools, platform 35, build-tools 35.0.0, and platform-tools as needed. Download endpoints and the Gradle checksum are fetched from the <a href="https://github.com/ayoolaowoilu/a-lex/blob/main/build-tool-links.json" target="_blank" rel="noopener">build-tool-links.json file in the A-LEX GitHub repository</a>; after that file is pushed, future tool downloads use the updated values. Existing cached tools are not replaced. Review and accept the Android SDK license in the terminal when prompted. The managed JDK/Gradle/SDK toolchain is cached under <code>~/.alex/toolchains/</code> (on Windows, under your user profile); generated projects and keystores are under <code>.alex/</code> in the directory where you run the build. If the download or license step fails, rerun the build after resolving the displayed cause; do not install API 34 manually for this template.</p>`,
  },
  {
    id: 'ios-toolchain',
    category: 'IOS',
    title: 'iOS project and IPA requirements',
    summary: 'Swift, Xcode, macOS signing requirements, Team ID, and the iOS feature boundary.',
    keywords: 'ios xcode xcodebuild swift 5 ipa archive export project only macos apple developer team id ALEX_IOS_TEAM_ID windows linux deployment target 15 webview',
    content: `
      <p class="docs-lead">The iOS target is a native Swift 5 application that displays the configured website in a WKWebView. A-LEX can generate the Xcode project on Windows, Linux, or macOS; Apple's Xcode tools are required to compile and sign an IPA.</p>
      <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Component</th><th>Requirement / role</th></tr></thead><tbody>
        <tr><td>Xcode and iOS SDK</td><td>Installed on macOS; Xcode provides the compiler, SDK, simulator/device build settings, and <code>xcodebuild</code>.</td></tr>
        <tr><td>Swift</td><td>Swift 5 source in the generated project.</td></tr>
        <tr><td>Deployment target</td><td>iOS 15.0.</td></tr>
        <tr><td>Signing</td><td>For a directly generated development IPA: macOS, Xcode signed in to an Apple Developer account, and a valid 10-character alphanumeric <code>ALEX_IOS_TEAM_ID</code>.</td></tr>
      </tbody></table></div>
      <h3>Generate a project without building an IPA</h3>
      <pre><code>alex build --platform ios --app-id "&lt;APP_ID&gt;" --project-only</code></pre>
      <p>The project is written under <code>.alex/projects/&lt;APP_ID&gt;-ios/</code>. Open <code>ALEX.xcodeproj</code> on a Mac to configure signing and build in Xcode. On Windows or Linux, a normal iOS build command generates the project and reports that Xcode is required for an IPA.</p>
      <h3>Build a signed development IPA on macOS</h3>
      <pre><code># Set the Team ID in your shell, then run:
alex build --platform ios --app-id "&lt;APP_ID&gt;" --output "my-app.ipa"</code></pre>
      <p>A-LEX invokes <code>xcodebuild</code> to archive the app and export <code>ALEX.ipa</code>. The resulting development IPA uses the provisioning profile selected by Xcode; it is not an App Store distribution build.</p>
      <div class="docs-callout docs-callout-warn"><strong>Feature boundary</strong><span>Android splash, onboarding, offline-site, and Firebase push settings are not applied to the current iOS WebView app.</span></div>`,
  },
  {
    id: 'settings-json',
    category: 'CONFIGURATION',
    title: 'App settings and settings.json',
    summary: 'Configure splash, onboarding, movable text layers, slide transitions, API integrations, and offline behavior.',
    keywords: 'settings json splash duration image image_source site-logo site-hero onboarding button primary_color secondary_color background button_color_source button_style radius width label skip cards slide layout image_fit image_position text_alignment text_elements title_size title_color title_x title_y description_size description_color slide_transition integrations API workmanager background configure',
    content: `
      <p class="docs-lead">The dashboard is the easiest way to edit settings. For automation, use a UTF-8 JSON file and run <code>alex configure --app-id "&lt;APP_ID&gt;" --file "settings.json"</code>. Use double-quoted keys and strings, no comments or trailing commas. The command merges supplied object keys into saved settings; an <code>onboarding</code> array replaces the slide list. Omitted values keep their defaults.</p>
      <div class="docs-callout"><strong>JSON value types matter</strong><span>Colors use six-digit <code>#RRGGBB</code> strings, switches use <code>true</code>/<code>false</code>, and numeric values are JSON numbers (not quoted strings). The generated Android app ignores unknown settings.</span></div>
      <details class="docs-details" open><summary>Splash screen · <code>splash</code></summary>
        <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Field</th><th>Allowed values / default</th><th>Meaning</th></tr></thead><tbody>
          <tr><td><code>type</code></td><td><code>static</code>, <code>lottie</code>, <code>slideshow</code> · default <code>static</code></td><td>Presentation mode. Selected artwork can use the slideshow presentation.</td></tr>
          <tr><td><code>duration</code></td><td>Integer 500–5000 · default 1800</td><td>Display duration in milliseconds.</td></tr>
          <tr><td><code>image</code></td><td>Boolean · default <code>false</code></td><td>Show the selected background image.</td></tr>
          <tr><td><code>image_source</code></td><td><code>upload</code>, <code>site-logo</code>, <code>site-hero</code> · default <code>upload</code></td><td>Where the background artwork comes from.</td></tr>
          <tr><td><code>show_site_icon</code></td><td>Boolean · default <code>false</code></td><td>Overlay the fetched website icon.</td></tr>
          <tr><td><code>show_text</code></td><td>Boolean · default <code>false</code></td><td>Show the website title.</td></tr>
        </tbody></table></div>
        <p>Upload splash artwork with <code>alex upload-media --app-id "&lt;APP_ID&gt;" --name splash --src "splash.png"</code>.</p>
      </details>
      <details class="docs-details"><summary>Onboarding appearance · <code>onboarding_settings</code></summary>
        <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Fields</th><th>Allowed values / defaults</th><th>Meaning</th></tr></thead><tbody>
          <tr><td><code>primary_color</code>, <code>secondary_color</code>, <code>background</code></td><td>Hex colors · <code>#5B4DFF</code>, <code>#475569</code>, <code>#FAF9FF</code></td><td>Primary and alternate accents, and screen background.</td></tr>
          <tr><td><code>button_color_source</code>, <code>button_color</code>, <code>button_text_color</code></td><td><code>primary</code>/<code>secondary</code>/<code>custom</code> · default primary; colors default <code>#5B4DFF</code>/<code>#FFFFFF</code></td><td>Select the button color and filled-button text color.</td></tr>
          <tr><td><code>button_style</code>, <code>button_radius</code></td><td><code>filled</code>/<code>outline</code>/<code>text</code> · default filled; integer 0–28 · default 10</td><td>Button appearance and corner radius in pixels.</td></tr>
          <tr><td><code>button_width</code>, <code>button_text_size</code></td><td>Integer 25–100 · default 66; integer 10–24 · default 14</td><td>Width as a percent of screen and text size in pixels.</td></tr>
          <tr><td><code>button_label</code>, <code>finish_label</code></td><td>1–32 characters · defaults <code>Continue</code>, <code>Get started</code></td><td>Labels before the last slide and on the final slide.</td></tr>
          <tr><td><code>button_placement</code>, <code>button_x</code>, <code>button_y</code></td><td><code>top</code>/<code>bottom</code> · default bottom; coordinates 0–100 · defaults 50 and 88 (top placement defaults y to 14)</td><td>Default vertical placement and button position as screen percentages.</td></tr>
          <tr><td><code>show_skip</code>, <code>use_cards</code>, <code>show_once</code></td><td>Boolean · all default <code>true</code></td><td>Show Skip, put slide content on cards, and show onboarding only on the first launch.</td></tr>
          <tr><td><code>slide_transition</code></td><td><code>cards</code>, <code>fade</code>, <code>slide</code>, <code>zoom</code>, <code>flip</code>, <code>rotate</code>, or <code>rise</code> · default <code>cards</code></td><td>Transition effect when moving between onboarding slides.</td></tr>
        </tbody></table></div>
      </details>
      <details class="docs-details"><summary>Onboarding slides · <code>onboarding</code></summary>
        <p>An array of up to five slide objects; an empty array uses a welcome slide from the website metadata. In the dashboard preview, tap a heading or description to edit it, drag it to position it, or use <b>Add text</b> for up to eight extra text layers per slide. Card width and height are percentages of the slide canvas.</p>
        <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Field</th><th>Allowed values / default</th><th>Meaning</th></tr></thead><tbody>
          <tr><td><code>title</code>, <code>description</code></td><td>Text · title defaults to <code>Welcome</code>; description defaults empty</td><td>Slide heading and supporting copy.</td></tr>
          <tr><td><code>layout</code></td><td><code>text</code>, <code>image</code>, <code>mixed</code>, <code>overlay</code> · default text</td><td>Text only, artwork only, artwork with a split text layout, or a full-screen background image behind text.</td></tr>
          <tr><td><code>image</code></td><td>Boolean · default <code>false</code></td><td>Enable artwork on the slide.</td></tr>
          <tr><td><code>image_fit</code>, <code>image_position_x</code>, <code>image_position_y</code></td><td><code>cover</code>/<code>contain</code>/<code>fill</code> · default cover; horizontal and vertical focus are integers 0–100 · default 50</td><td>Artwork fit and focal position. Legacy <code>image_position</code> values are still accepted as a vertical-focus fallback.</td></tr>
          <tr><td><code>text_alignment</code></td><td><code>left</code>, <code>center</code>, <code>right</code> · default center</td><td>Align slide text.</td></tr>
          <tr><td><code>title_size</code>, <code>description_size</code></td><td>Integer 10–48 · defaults 25 and 15</td><td>Text size in scaled pixels.</td></tr>
          <tr><td><code>title_color</code>, <code>description_color</code></td><td>Hex colors · defaults <code>#232237</code> and <code>#77778B</code></td><td>Independent heading and description colors.</td></tr>
          <tr><td><code>title_x</code>, <code>title_y</code>, <code>description_x</code>, <code>description_y</code></td><td>Integer 4–96 · positions default to the center and layout-specific vertical positions</td><td>Text positions as percentages of the card. Dragging text in the dashboard updates these values.</td></tr>
          <tr><td><code>title_alignment</code>, <code>description_alignment</code>, <code>title_bold</code>, <code>description_bold</code></td><td>Alignment <code>left</code>/<code>center</code>/<code>right</code>; bold values are booleans</td><td>Per-layer alignment and weight.</td></tr>
          <tr><td><code>text_elements</code></td><td>Array of up to eight objects: <code>text</code> (up to 240 chars), <code>x</code>/<code>y</code> (4–96), <code>size</code> (10–48), <code>color</code> (#RRGGBB), <code>alignment</code>, <code>bold</code></td><td>Additional movable text layers created with Add text. Each object defaults to center position, 20px, centered alignment, and not bold.</td></tr>
          <tr><td><code>card_color</code>, <code>card_radius</code>, <code>card_shadow</code></td><td>Hex color · default <code>#FFFFFF</code>; integer 0–40 · default 24; boolean · default true</td><td>Card surface color, radius in pixels, and shadow.</td></tr>
          <tr><td><code>card_width</code>, <code>card_height</code></td><td>Integer 40–100 · defaults 88 and 78</td><td>Card dimensions as percentages of the available slide canvas.</td></tr>
          <tr><td><code>show_skip</code>, <code>button_label</code></td><td>Boolean · default true; text up to 32 characters · default empty</td><td>Per-slide Skip visibility and an optional Continue/Finish label override.</td></tr>
        </tbody></table></div>
        <p>For slide images, use <code>alex upload-media --app-id "&lt;APP_ID&gt;" --name slide-0 --src "welcome.png"</code> (names run from <code>slide-0</code> to <code>slide-4</code>). Image-only and overlay layouts require artwork.</p>
      </details>
      <details class="docs-details"><summary>API and background work · <code>integrations</code></summary>
        <p>The dashboard's <b>Integrations</b> tab saves optional app-owner settings under <code>integrations.onboarding_close</code> and <code>integrations.background</code>. Each request supports an HTTPS endpoint, <code>GET</code>/<code>POST</code>/<code>PUT</code>/<code>DELETE</code>, JSON headers, and an optional JSON body. The close request can run on finish, Skip, or both.</p>
        <p>Background requests use Android WorkManager, with a minimum interval of 15 minutes and optional unmetered-network and charging constraints. Android may defer this work, and it never blocks onboarding.</p>
        <div class="docs-callout docs-callout-warn"><strong>Do not store server secrets in an APK</strong><span>Endpoints, headers, and request bodies compiled into the app can be extracted. Use only values safe to expose to app users.</span></div>
      </details>
      <details class="docs-details"><summary>Offline behavior · <code>offline</code></summary>
        <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Field</th><th>Allowed values / default</th><th>Meaning</th></tr></thead><tbody>
          <tr><td><code>source</code></td><td><code>fallback</code>, <code>github</code>, <code>upload</code> · default fallback</td><td>Choose a message, GitHub repository, or uploaded static-site ZIP.</td></tr>
          <tr><td><code>title</code>, <code>message</code></td><td>Text up to 100 / 500 characters · defaults <code>You're offline</code> / <code>Reconnect to the internet and try again.</code></td><td>Fallback page heading and message.</td></tr>
          <tr><td><code>repository</code></td><td>GitHub repository URL · required for GitHub source</td><td>For example <code>https://github.com/owner/site</code>.</td></tr>
          <tr><td><code>branch</code></td><td>1–200 characters · default <code>main</code></td><td>Git branch to fetch.</td></tr>
          <tr><td><code>directory</code></td><td>Optional relative path</td><td>Subfolder inside the archive, such as <code>dist</code>; absolute paths and parent traversal are rejected.</td></tr>
        </tbody></table></div>
        <p>Private GitHub credentials are stored separately in the dashboard; never put tokens in this JSON file. Uploaded ZIPs must contain an <code>index.html</code>.</p>
      </details>
      <p class="docs-footnote">The app icon, website metadata, and Firebase Android configuration are managed separately: use <code>alex icon</code>, <code>alex upload-media</code>, or <code>alex upload-firebase</code>. The current iOS WebView target does not apply Android settings.</p>`,
  },
  {
    id: 'troubleshooting',
    category: 'TROUBLESHOOTING',
    title: 'Build errors and how to fix them',
    summary: 'SDK downloads, license prompts, settings errors, signing, and platform-specific failures.',
    keywords: 'error failure troubleshoot sdk manager sdkmanager android cli license package platforms android-35 build-tools 35.0.0 cache download network ALEX_KEYSTORE_PASSWORD inconsistent jvm target compileSdk 34 core 1.15.0 ios xcode team signing settings invalid field notification red',
    content: `
      <p class="docs-lead">Start with the exact error in the terminal log. A-LEX reports each build stage and preserves the generated project/logs locally so you can inspect the Gradle or Xcode output.</p>
      <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Message / symptom</th><th>What to do</th></tr></thead><tbody>
        <tr><td>Android SDK license prompt</td><td>Read and accept the Android SDK license in the terminal. The first build installs platform 35 and build-tools 35.0.0; rerun the build after accepting.</td></tr>
        <tr><td>Package/platform not found or download fails</td><td>Check network access to Google's Android repository and the displayed SDK CLI output. Rerun the build so A-LEX can continue setup; the generated project needs API 35, not API 34.</td></tr>
        <tr><td><code>ALEX_KEYSTORE_PASSWORD is not set</code></td><td>The CLI creates and passes the local signing password to Gradle automatically. Use the current A-LEX CLI build; you should not have to define this variable manually. If an old generated project is being built outside A-LEX, rebuild it with the CLI to refresh its generated Gradle files.</td></tr>
        <tr><td>Dependency requires compile SDK 35</td><td>The current template compiles against API 35. If an old generated project still says 34, run <code>alex build</code> again to regenerate it.</td></tr>
        <tr><td>Java/Kotlin JVM-target mismatch</td><td>The current template targets JVM 17 for both Java and Kotlin. Regenerate an old project with the current CLI instead of changing only one target.</td></tr>
        <tr><td>Settings validation error</td><td>For dashboard/API settings errors, follow the notification's <b>Open field</b> action; A-LEX opens the right tab, highlights the invalid control in red, and displays the reason. Correct the field and save again.</td></tr>
        <tr><td>iOS project generated, but no IPA</td><td>This is expected on Windows/Linux or when signing isn't configured. Build the IPA on macOS with Xcode and a valid <code>ALEX_IOS_TEAM_ID</code>; use <code>--project-only</code> when you only need the Xcode project.</td></tr>
        <tr><td>Output file already exists</td><td>Choose a new <code>--output</code> path. A-LEX does not overwrite existing APK/IPA files.</td></tr>
      </tbody></table></div>
      <div class="docs-callout"><strong>Still stuck?</strong><span>Keep the terminal open and use the timestamped log in <code>.alex/logs/</code> to capture the complete event/subprocess output. The generated project is also retained in <code>.alex/projects/</code> for inspection.</span></div>`,
  },
  {
    id: 'outputs-and-logs',
    category: 'OUTPUTS & LOGS',
    title: 'Find the app, generated project, and logs',
    summary: 'Artifact paths, local project/cache locations, signing, and terminal event logs.',
    keywords: 'output apk ipa path artifact logs terminal timestamped file .alex/projects .alex/logs .alex/keystores keystore signing local privacy cache toolchains build files',
    content: `
      <p class="docs-lead">Successful builds print the final APK/IPA path in a highlighted completion message. Unless you pass <code>--output</code>, the APK is written to the current directory using the app name (for example, <code>My App.apk</code>); the iOS IPA uses <code>alex-&lt;APP_ID&gt;.ipa</code> when generated directly on a Mac.</p>
      <div class="docs-table-wrap"><table class="docs-table"><thead><tr><th>Path</th><th>Contents</th></tr></thead><tbody>
        <tr><td><code>.alex/projects/&lt;APP_ID&gt;/</code></td><td>Generated Android Gradle project and build output.</td></tr>
        <tr><td><code>.alex/projects/&lt;APP_ID&gt;-ios/</code></td><td>Generated iOS Xcode project; Xcode archive/export workspace is created here for an IPA build.</td></tr>
        <tr><td><code>.alex/keystores/</code></td><td>Local Android release keystore created and reused by this computer's builds.</td></tr>
        <tr><td><code>.alex/logs/</code></td><td>Timestamped log files containing CLI events and subprocess output.</td></tr>
        <tr><td><code>~/.alex/toolchains/</code></td><td>Managed JDK, Gradle, and Android SDK downloads, shared between builds from this user account.</td></tr>
      </tbody></table></div>
      <p>Use <code>--output "release/my-app.apk"</code> or <code>--output "release/my-app.ipa"</code> to choose a destination. The parent directory is created if needed, but the file must not already exist. Generated projects, logs, SDK caches, and signing keys remain local to the build computer.</p>`,
  },
];
const docsSearchText = section =>
  `${section.title} ${section.category} ${section.summary} ${section.keywords} ${section.content.replace(/<[^>]*>/g, ' ')}`.toLowerCase();

// ── Quick Search (⌘K) ───────────────────────────────────────────────────────
async function openQuickSearch() {
  if (document.querySelector('#quick-search-modal')) return;
  if (!state.apps) {
    try { state.apps = (await api('/apps')).apps || []; } catch { state.apps = []; }
  }
  const modal = document.createElement('div');
  modal.id = 'quick-search-modal';
  modal.className = 'modal-backdrop';
  modal.innerHTML = `
    <div class="panel modal quick-search" role="dialog" aria-modal="true" aria-label="Quick search">
      <div class="quick-search-head">
        <span class="qs-icon" aria-hidden="true">${icons.search}</span>
        <input type="text" id="qs-input" placeholder="Search apps, tabs (splash, icon, build…), or actions…" autocomplete="off">
        <kbd>ESC</kbd>
      </div>
      <div class="quick-search-list" id="qs-list"></div>
      <div class="qs-footer">
        <span><kbd>↑↓</kbd> Navigate</span>
        <span><kbd>↵</kbd> Open</span>
        <span><kbd>ESC</kbd> Close</span>
      </div>
    </div>`;
  document.body.append(modal);
  const input = modal.querySelector('#qs-input');
  const list = modal.querySelector('#qs-list');

  const appsList = state.apps || [];
  const allItems = [
    ...appsList.map(a => ({
      group: 'Apps',
      icon: icons.phone,
      label: a.name,
      meta: `${a.package} · ${a.verified ? 'Verified' : 'Needs verification'}`,
      keywords: `${a.name} ${a.package} ${a.url}`,
      action: () => navigate(`/app/${encodeURIComponent(a.id)}`),
    })),
    { group: 'Quick actions', icon: icons.plus, label: 'Create new app', meta: '3-step wizard', keywords: 'new create add app', action: () => { if (location.pathname !== '/dashboard') navigate('/dashboard?new=1'); else showNewApp(); } },
    ...appsList.flatMap(a => ['Verification', 'Icon', 'Splash', 'Onboarding', 'Notifications', 'Offline', 'Build'].map(tab => ({
      group: 'App settings',
      icon: icons.sparkles,
      label: `${a.name} → ${tab}`,
      meta: tab,
      keywords: `${a.name} ${tab} ${a.package}`,
      searchOnly: true,
      action: () => navigate(`/app/${encodeURIComponent(a.id)}?tab=${encodeURIComponent(tab)}`),
    }))),
    { group: 'Navigate', icon: icons.apps, label: 'My Apps', meta: 'Dashboard', keywords: 'dashboard home apps', action: () => navigate('/dashboard') },
    { group: 'Navigate', icon: icons.terminal, label: 'CLI Guide', meta: 'Local APK commands', keywords: 'cli terminal commands apk', action: () => navigate('/cli') },
    { group: 'Navigate', icon: icons.book, label: 'Documentation', meta: 'Settings and troubleshooting', keywords: 'docs help settings errors', action: () => navigate('/docs') },
    ...docsSections.map(section => ({
      group: 'Documentation',
      icon: icons.book,
      label: section.title,
      meta: `${section.category} · ${section.summary}`,
      keywords: `${section.title} ${section.category} ${section.summary} ${section.keywords} ${section.content.replace(/<[^>]*>/g, ' ')}`,
      searchOnly: true,
      action: () => navigate(`/docs?section=${encodeURIComponent(section.id)}`),
    })),
    { group: 'Navigate', icon: icons.compass, label: 'Product tour', meta: '5-step walkthrough', keywords: 'tour guide help', action: () => navigate('/tour') },
    { group: 'Navigate', icon: icons.settings, label: 'Account settings', meta: state.user?.email || 'Settings', keywords: 'settings account profile', action: () => navigate('/settings') },
  ];

  let activeIdx = 0;
  let filtered = [];

  const render = () => {
    const q = input.value.trim().toLowerCase();
    filtered = q
      ? allItems.filter(it => it.label.toLowerCase().includes(q) || it.meta.toLowerCase().includes(q) || (it.keywords || '').toLowerCase().includes(q))
      : allItems.filter(it => !it.searchOnly);
    activeIdx = Math.min(activeIdx, Math.max(filtered.length - 1, 0));
    if (!filtered.length) {
      list.innerHTML = `<div class="qs-empty">No matches for “${esc(input.value.trim())}”.</div>`;
      return;
    }
    let lastGroup = '';
    list.innerHTML = filtered.map((it, i) => {
      const groupHead = it.group !== lastGroup ? `<div class="qs-group-label">${esc(it.group)}</div>` : '';
      lastGroup = it.group;
      return `${groupHead}<button type="button" class="qs-item ${i === activeIdx ? 'active' : ''}" data-qs-idx="${i}">
        <span class="qs-item-left"><span class="qs-item-icon">${it.icon}</span><strong>${esc(it.label)}</strong></span>
        <span class="qs-item-meta">${esc(it.meta)}</span>
      </button>`;
    }).join('');
    list.querySelector('.qs-item.active')?.scrollIntoView({ block: 'nearest' });
  };

  input.addEventListener('input', () => { activeIdx = 0; render(); });
  input.addEventListener('keydown', e => {
    if (e.key === 'ArrowDown') { e.preventDefault(); activeIdx = (activeIdx + 1) % Math.max(filtered.length, 1); render(); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); activeIdx = (activeIdx - 1 + Math.max(filtered.length, 1)) % Math.max(filtered.length, 1); render(); }
    else if (e.key === 'Enter' && filtered[activeIdx]) { e.preventDefault(); modal.remove(); filtered[activeIdx].action(); }
  });
  list.addEventListener('pointerover', e => {
    const btn = e.target.closest('[data-qs-idx]');
    if (!btn) return;
    const idx = Number(btn.dataset.qsIdx);
    if (idx !== activeIdx) {
      activeIdx = idx;
      list.querySelectorAll('.qs-item').forEach((el, i) => el.classList.toggle('active', i === activeIdx));
    }
  });
  list.addEventListener('click', e => {
    const btn = e.target.closest('[data-qs-idx]');
    if (!btn) return;
    const item = filtered[Number(btn.dataset.qsIdx)];
    modal.remove();
    item?.action();
  });
  modal.addEventListener('click', e => { if (e.target === modal) modal.remove(); });
  render();
  input.focus();
}

// ── Gamified App Setup Progress Calculator ──────────────────────────────────
function appProgress(a) {
  const cfg = a.config_json || {};
  const steps = [
    { key: 'verified', label: 'Verify website ownership', tab: 'Verification', done: !!a.verified },
    { key: 'icon', label: 'Choose an app icon', tab: 'Icon', done: !!a.icon_path },
    { key: 'splash', label: 'Configure the splash screen', tab: 'Splash', done: !!(cfg.splash && (cfg.splash.image || cfg.splash.show_text || cfg.splash.show_site_icon)) },
    { key: 'onboarding', label: 'Design onboarding slides', tab: 'Onboarding', done: Array.isArray(cfg.onboarding) && cfg.onboarding.length > 0 },
  ];
  const doneCount = steps.filter(s => s.done).length;
  return { steps, doneCount, total: steps.length, pct: Math.round((doneCount / steps.length) * 100) };
}

const onboardingPagePresets = {
  google: {
    card_color: '#FFFFFF', card_radius: 24, card_shadow: false, card_width: 88, card_height: 78,
    title_size: 26, title_color: '#202124', title_x: 50, title_y: 36, title_alignment: 'center', title_bold: true,
    description_size: 15, description_color: '#5F6368', description_x: 50, description_y: 65,
    description_alignment: 'center', description_bold: false, text_alignment: 'center',
  },
  figma: {
    card_color: '#F2EEFF', card_radius: 30, card_shadow: true, card_width: 90, card_height: 80,
    title_size: 27, title_color: '#26243A', title_x: 50, title_y: 36, title_alignment: 'center', title_bold: true,
    description_size: 15, description_color: '#625F77', description_x: 50, description_y: 66,
    description_alignment: 'center', description_bold: false, text_alignment: 'center',
  },
  editorial: {
    card_color: '#F6F3EA', card_radius: 18, card_shadow: false, card_width: 92, card_height: 82,
    title_size: 29, title_color: '#28251F', title_x: 50, title_y: 36, title_alignment: 'left', title_bold: true,
    description_size: 15, description_color: '#6D685E', description_x: 50, description_y: 66,
    description_alignment: 'left', description_bold: false, text_alignment: 'left',
  },
};

function readinessChecklistItems(a) {
  const { steps } = appProgress(a);
  const pending = steps.filter(step => !step.done);
  const completed = steps.filter(step => step.done);
  const renderSteps = (items, done) => items.map(step => `<li class="${done ? 'is-done' : 'is-pending'}">
    <span class="readiness-checkmark" aria-hidden="true">${done ? '✓' : '○'}</span>
    <span>${step.label}</span>
    ${done ? '<small>Done</small>' : `<button type="button" data-readiness-app="${esc(a.id)}" data-readiness-tab="${step.tab}">Set up</button>`}
  </li>`).join('');
  return `${pending.length ? `<li class="readiness-group-heading">Still to do (${pending.length})</li>${renderSteps(pending, false)}` : ''}
    ${completed.length ? `<li class="readiness-group-heading">Completed (${completed.length})</li>${renderSteps(completed, true)}` : ''}`;
}

function showReadinessModal(a, onOpenTab, trigger) {
  const progress = appProgress(a);
  const pendingCount = progress.total - progress.doneCount;
  const modal = document.createElement('div');
  modal.className = 'modal-backdrop readiness-modal-backdrop';
  modal._returnFocus = trigger;
  modal.innerHTML = `
    <section class="panel modal readiness-modal" role="dialog" aria-modal="true" aria-labelledby="readiness-modal-title">
      <button class="icon-btn close-modal" type="button" data-readiness-close aria-label="Close readiness checklist">×</button>
      <span class="readiness-modal-kicker">APP SETUP</span>
      <h2 id="readiness-modal-title">${esc(a.name)} readiness</h2>
      <p class="readiness-modal-intro">${pendingCount
        ? `${pendingCount} setup ${pendingCount === 1 ? 'step' : 'steps'} left to finish.`
        : 'Everything is set up. Your app is ready to build.'}</p>
      <div class="readiness-modal-progress-label"><span>${progress.doneCount} of ${progress.total} complete</span><strong>${progress.pct}%</strong></div>
      <div class="readiness-modal-track" role="progressbar" aria-label="App setup progress" aria-valuemin="0" aria-valuemax="${progress.total}" aria-valuenow="${progress.doneCount}"><i style="width:${progress.pct}%"></i></div>
      <ul class="readiness-checklist">${readinessChecklistItems(a)}</ul>
    </section>`;
  const close = () => {
    modal.remove();
    if (trigger?.isConnected) trigger.focus();
  };
  modal.addEventListener('click', event => {
    if (event.target === modal || event.target.closest('[data-readiness-close]')) {
      close();
      return;
    }
    const action = event.target.closest('[data-readiness-tab]');
    if (action && modal.contains(action)) {
      const { readinessApp, readinessTab } = action.dataset;
      modal.remove();
      onOpenTab(readinessApp, readinessTab);
    }
  });
  document.body.append(modal);
  modal.querySelector('[data-readiness-close]').focus();
}

function wireReadinessChecklist(container, getApp, onOpenTab) {
  if (container._readinessHandler) container.removeEventListener('click', container._readinessHandler);
  container._readinessHandler = event => {
    const trigger = event.target.closest('[data-readiness-toggle]');
    if (!trigger || !container.contains(trigger)) return;
    const app = getApp(trigger.dataset.readinessApp);
    if (app) showReadinessModal(app, onOpenTab, trigger);
  };
  container.addEventListener('click', container._readinessHandler);
}

// ── Shared Chrome (Public Header & App Shell) ───────────────────────────────
function header() {
  const signedIn = !!state.user;
  return `<header class="topbar">
    <a class="brand" href="${signedIn ? '/dashboard' : '/'}" aria-label="A-LEX home"><img class="brand-logo" src="/static/logo.svg" alt="A-LEX"></a>
    <nav class="nav">
      <a class="haptic-link" href="/tour" data-text="Product tour">Product tour</a>
      ${signedIn
        ? '<a class="button" href="/dashboard">Open Dashboard <span class="btn-arrow">→</span></a>'
        : '<a class="haptic-link" href="/login" data-text="Log in">Log in</a><a class="button" href="/register">Get started</a>'}
    </nav>
  </header>`;
}

function gifCard(image, caption) {
  return `<article class="gif-card"><img src="${gif(image)}" alt="${esc(caption)}" loading="lazy"><p>${esc(caption)}</p></article>`;
}

const navLinks = [
  [icons.apps, 'My Apps', '/dashboard'],
  [icons.plus, 'New App', '/dashboard?new=1'],
  [icons.terminal, 'CLI Guide', '/cli'],
  [icons.book, 'Documentation', '/docs'],
  [icons.compass, 'Product tour', '/tour'],
  [icons.settings, 'Settings', '/settings'],
];

function shell(content, active = 'My Apps') {
  const collapsed = state.sidebarCollapsed ? 'is-collapsed' : '';
  const email = state.user?.email || '';
  const initial = (email[0] || 'A').toUpperCase();
  return `<div class="layout ${collapsed}">
    <aside class="sidebar">
      <div class="sidebar-top">
        <a class="brand" href="/dashboard" aria-label="A-LEX dashboard"><img class="brand-logo" src="/static/logo.svg" alt="A-LEX"></a>
        <button type="button" class="icon-btn sidebar-toggle" id="sidebar-toggle" title="Toggle sidebar" aria-label="Toggle sidebar">${icons.sidebarToggle}</button>
      </div>
      <nav class="side-nav">
        ${navLinks.map(([icon, name, url]) => `<a class="side-link ${name === active ? 'active' : ''}" href="${url}" title="${esc(name)}"><span class="side-icon" aria-hidden="true">${icon}</span><span class="side-label">${name}</span></a>`).join('')}
      </nav>
      <span class="side-spacer"></span>
      <div class="sidebar-user">
        <div class="user-badge" title="${esc(email)}">
          <span class="user-avatar" aria-hidden="true">${esc(initial)}</span>
          <div class="user-meta">
            <span class="side-email">${esc(email)}</span>
            <small class="user-role">Workspace</small>
          </div>
        </div>
        <button type="button" class="icon-btn logout-icon-btn" id="logout" title="Log out" aria-label="Log out">${icons.logout}</button>
      </div>
    </aside>
    <div class="sidebar-backdrop" id="sidebar-backdrop"></div>
    <div class="workspace-col">
      <div class="workspace-topbar">
        <button type="button" class="icon-btn mobile-menu-btn" id="mobile-menu-btn" aria-label="Open menu">${icons.sidebarToggle}</button>
        <a class="brand mobile-top-brand" href="/dashboard" aria-label="A-LEX dashboard"><img class="brand-logo" src="/static/logo.svg" alt="A-LEX"></a>
        <button type="button" class="qs-trigger" id="qs-trigger" aria-label="Quick search">
          <span class="qs-trigger-left">${icons.search}<span>Search apps &amp; actions…</span></span>
          <kbd>⌘K</kbd>
        </button>
      </div>
      <main class="main-content">${content}</main>
    </div>
  </div>`;
}

function wireShell() {
  document.querySelector('#logout')?.addEventListener('click', signOut);
  document.querySelector('#qs-trigger')?.addEventListener('click', openQuickSearch);
  const layout = document.querySelector('.layout');
  const closeMobile = () => layout?.classList.remove('mobile-nav-open');
  document.querySelector('#sidebar-toggle')?.addEventListener('click', () => {
    if (window.innerWidth <= 850) {
      closeMobile();
      return;
    }
    state.sidebarCollapsed = !state.sidebarCollapsed;
    localStorage.setItem('alex_sidebar_collapsed', String(state.sidebarCollapsed));
    layout?.classList.toggle('is-collapsed', state.sidebarCollapsed);
  });
  document.querySelector('#mobile-menu-btn')?.addEventListener('click', () => {
    layout?.classList.toggle('mobile-nav-open');
  });
  document.querySelector('#sidebar-backdrop')?.addEventListener('click', closeMobile);
}

// ── Public Landing Page ─────────────────────────────────────────────────────
function landing() {
  const signedIn = !!state.user;
  const offlineArt = `<div class="feature-art-svg" aria-hidden="true"><svg viewBox="0 0 320 180" fill="none" xmlns="http://www.w3.org/2000/svg"><rect width="320" height="180" rx="10" fill="#F3F2FF"/><rect x="108" y="22" width="104" height="136" rx="18" fill="#252343"/><rect x="114" y="28" width="92" height="124" rx="13" fill="#FFFFFF"/><circle cx="160" cy="68" r="18" fill="#EFEDFF"/><path d="M150 66c5.5-4.5 14.5-4.5 20 0M154 71c3.3-2.6 8.7-2.6 12 0M160 76.5h.01" stroke="#5B4DFF" stroke-width="2.5" stroke-linecap="round"/><path d="M151 77l18-18" stroke="#CF3F51" stroke-width="2.5" stroke-linecap="round"/><rect x="132" y="96" width="56" height="6" rx="3" fill="#252343"/><rect x="138" y="108" width="44" height="4" rx="2" fill="#B6B4CC"/><rect x="134" y="122" width="52" height="16" rx="6" fill="#5B4DFF"/></svg></div>`;
  const launchSteps = [
    { num: '1', title: 'Verify domain', sub: 'One-click ownership check', cmd: 'alex verify --app-id my-site', badge: 'VERIFIED' },
    { num: '2', title: 'Brand & customize', sub: 'Icon, splash & onboarding', cmd: 'alex configure --app-id my-site', badge: 'SAVED' },
    { num: '3', title: 'Build signed APK', sub: 'Compiled locally via CLI', cmd: 'alex build --app-id my-site', badge: 'APK READY' },
  ];
  root.innerHTML = `<div class="landing-page">${header()}<main>
    <section class="hero">
      <div class="hero-copy">
        <div class="eyebrow">Your web experience, everywhere</div>
        <h1>Your website.<br><span>Now an app.</span></h1>
        <p>Turn any website into a branded Android app. Verify your domain, customize the experience, and build a signed APK from one simple dashboard.</p>
        <div class="hero-actions">
          <a class="button" href="${signedIn ? '/dashboard' : '/register'}">${signedIn ? 'Open Dashboard' : 'Create your first app'} <span class="btn-arrow">→</span></a>
          <a class="button secondary" href="/tour">Take the product tour</a>
        </div>
        <div class="hero-note">No Android development experience needed.</div>
      </div>
      <div class="demo-frame"><img src="${gif('hero-demo')}" alt="A-LEX app builder preview"></div>
    </section>
    <section class="section">
      <div class="section-heading">
        <div class="eyebrow">Everything you need</div>
        <h2>From website to installable app</h2>
        <p>A guided workflow with the essentials built in.</p>
      </div>
      <div class="feature-grid">
        ${[
          ['ownership', 'Ownership verification', 'Prove control of your domain before any release.'],
          ['onboarding', 'Onboarding slides', 'Introduce your app with a polished first-run flow.'],
          ['splash', 'Splash animations', 'Welcome users with a custom splash experience.'],
          ['notifications', 'Push notifications', 'Connect Firebase Cloud Messaging for push.'],
          ['offline-svg', 'Offline mode', 'Show a custom fallback site when offline.'],
          ['build', 'Local APK builds', 'Build and sign your APK on your own computer.'],
        ].map(([img, title, desc]) => `<article class="feature">${img === 'offline-svg' ? offlineArt : `<img src="${gif(img)}" alt="${title}" loading="lazy">`}<h3>${title}</h3><p>${desc}</p></article>`).join('')}
      </div>
    </section>
    <section class="cta-launchpad-wrap">
      <div class="cta-launchpad">
        <div class="cta-copy">
          <div class="eyebrow">Ready when you are</div>
          <h2>Put your website in your users’ hands.</h2>
          <p>Keep your signing keys on your own computer. Customize your icon, splash, and onboarding—then build a signed Android APK in minutes.</p>
          <div class="cta-actions">
            <a class="button" href="${signedIn ? '/dashboard' : '/register'}">${signedIn ? 'Open Dashboard' : 'Get started for free'} <span class="btn-arrow">→</span></a>
            <a class="haptic-link cta-tour-link" href="/tour">Explore the 5-step tour →</a>
          </div>
        </div>
        <div class="cta-visual">
          <div class="launch-track" role="tablist" aria-label="Launch steps">
            ${launchSteps.map((s, i) => `<button type="button" class="launch-step ${i === 2 ? 'active' : ''}" data-launch-step="${i}"><span class="step-dot">${s.num}</span><div><strong>${s.title}</strong><small>${s.sub}</small></div></button>`).join('')}
          </div>
          <div class="launch-cli-pill">
            <span class="cli-prompt">$</span>
            <code id="launch-cli-cmd">${launchSteps[2].cmd}</code>
            <span class="cli-ready" id="launch-cli-badge">${launchSteps[2].badge}</span>
          </div>
        </div>
      </div>
    </section>
  </main><footer class="footer">A-LEX · Website to Android app builder</footer></div>`;

  const stepBtns = [...root.querySelectorAll('[data-launch-step]')];
  const cmdEl = root.querySelector('#launch-cli-cmd');
  const badgeEl = root.querySelector('#launch-cli-badge');
  const selectStep = idx => {
    const s = launchSteps[idx];
    if (!s) return;
    stepBtns.forEach((b, i) => b.classList.toggle('active', i === idx));
    cmdEl.textContent = s.cmd;
    badgeEl.textContent = s.badge;
  };
  stepBtns.forEach((b, i) => {
    b.addEventListener('click', () => selectStep(i));
    b.addEventListener('mouseenter', () => selectStep(i));
  });
}

// ── Auth Pages (Login / Register) ───────────────────────────────────────────
function authPage(register) {
  if (state.user) {
    const next = safeNextPath();
    navigate(next || '/dashboard', { replace: true });
    return;
  }
  const next = safeNextPath();
  const nextQuery = next ? `?next=${encodeURIComponent(next)}` : '';
  root.innerHTML = `<main class="auth-wrap">
    <aside class="auth-side">
      <a class="brand" href="/" aria-label="A-LEX home"><img class="brand-logo" src="/static/logo.svg" alt="A-LEX"></a>
      <div>
        <div class="eyebrow">A better mobile experience</div>
        <h1>Your website deserves an app icon.</h1>
        <p>Build and sign your Android app without starting from scratch.</p>
      </div>
      <a href="/tour" class="haptic-link">See how it works →</a>
    </aside>
    <section class="auth-main">
      <form class="auth-form-frameless" id="auth-form">
        <a class="brand mobile-only" href="/" aria-label="A-LEX home"><img class="brand-logo" src="/static/logo.svg" alt="A-LEX"></a>
        <h2>${register ? 'Create your account' : 'Welcome back'}</h2>
        <p>${register ? 'Start turning your website into an app.' : 'Log in to manage your apps and builds.'}</p>
        <div class="field">
          <label for="email">Email</label>
          <input id="email" name="email" type="email" autocomplete="email" placeholder="you@example.com" required>
        </div>
        <div class="field">
          <label for="password">Password ${register ? '(10+ characters)' : ''}</label>
          <div class="password-wrap">
            <input id="password" name="password" type="password" minlength="${register ? 10 : 1}" autocomplete="${register ? 'new-password' : 'current-password'}" required>
            <button type="button" class="eye-btn" data-toggle-pw="password" aria-label="Toggle password visibility">👁</button>
          </div>
        </div>
        ${register ? `<div class="field">
          <label for="confirm-password">Confirm password</label>
          <div class="password-wrap">
            <input id="confirm-password" name="confirm_password" type="password" minlength="10" autocomplete="new-password" required>
            <button type="button" class="eye-btn" data-toggle-pw="confirm-password" aria-label="Toggle confirm password visibility">👁</button>
          </div>
        </div>` : ''}
        <div class="form-error" id="form-error" role="alert"></div>
        <button style="width:100%" type="submit" id="auth-submit">${register ? 'Create account' : 'Log in'}</button>
        <p class="auth-switch">${register ? 'Already have an account?' : 'New to A-LEX?'} <a class="haptic-link" href="/${register ? 'login' : 'register'}${nextQuery}">${register ? 'Log in' : 'Create an account'}</a></p>
      </form>
    </section>
  </main>`;

  const form = document.querySelector('#auth-form');
  form.querySelectorAll('[data-toggle-pw]').forEach(btn => {
    btn.addEventListener('click', () => {
      const target = document.getElementById(btn.dataset.togglePw);
      if (!target) return;
      target.type = target.type === 'password' ? 'text' : 'password';
      btn.classList.toggle('is-visible', target.type === 'text');
    });
  });

  form.onsubmit = async e => {
    e.preventDefault();
    const f = new FormData(e.target);
    const errorBox = document.querySelector('#form-error');
    const submitBtn = document.querySelector('#auth-submit');
    errorBox.textContent = '';
    if (register && f.get('password') !== f.get('confirm_password')) {
      errorBox.textContent = 'Passwords do not match.';
      form.querySelector('#confirm-password').focus();
      return;
    }
    setBtnLoading(submitBtn, true);
    try {
      errorBox.textContent = 'Connecting to A-LEX…';
      await waitForApiReady();
      errorBox.textContent = '';
      await post(register ? '/register' : '/login', { email: f.get('email'), password: f.get('password') });
      await ensureSession(true);
      haptic(14);
      navigate(safeNextPath() || '/dashboard', { replace: true });
    } catch (err) {
      setBtnLoading(submitBtn, false);
      errorBox.textContent = err.status === 503
        ? 'A-LEX could not complete that request (503). Please try again.'
        : err.message;
      if (register && err.status === 409) {
        errorBox.insertAdjacentHTML('beforeend', ` <a href="/login${nextQuery}">Log in instead</a>.`);
      }
    }
  };
}

function safeNextPath() {
  const next = new URLSearchParams(location.search).get('next');
  if (!next || !next.startsWith('/') || next.startsWith('//') || next.startsWith('/login') || next.startsWith('/register')) {
    return null;
  }
  return next;
}

function requireAuthRedirect() {
  const dest = location.pathname + location.search;
  navigate(`/login?next=${encodeURIComponent(dest)}`, { replace: true });
}

// ── Dashboard (My Apps) ─────────────────────────────────────────────────────
async function dashboard() {
  if (!state.user) return requireAuthRedirect();
  root.innerHTML = shell(`<div class="page-head"><div><h1>My Apps</h1><p>Manage your websites, verification, and Android builds.</p></div><button id="new-app">＋ New app</button></div><div class="app-grid"><div class="panel skeleton-card"></div><div class="panel skeleton-card"></div></div>`, 'My Apps');
  wireShell();

  try {
    const { apps = [] } = await api('/apps');
    state.apps = apps;
    const firstUnverified = apps.find(a => !a.verified);
    root.innerHTML = shell(`
      <div class="page-head">
        <div>
          <h1>My Apps</h1>
          <p>Manage your websites, verification, and Android builds.</p>
        </div>
        <button id="new-app">＋ New app</button>
      </div>
      ${firstUnverified ? `<div class="inline-notice"><span class="inline-notice-icon" aria-hidden="true">${icons.shieldAlert}</span><span>Some apps still need domain ownership verification before you can build an APK.</span><a class="haptic-link inline-notice-link" href="/app/${encodeURIComponent(firstUnverified.id)}?tab=Verification">Verify ${esc(firstUnverified.name)} →</a></div>` : ''}
      ${apps.length
        ? `<div class="app-grid">${apps.map(appCard).join('')}</div>`
        : '<div class="empty-frameless"><h2>No apps yet</h2><p>Create your first app to start the guided setup.</p><button id="empty-new">Create your first app</button></div>'}
    `, 'My Apps');
    wireShell();
    document.querySelector('#new-app').onclick = showNewApp;
    document.querySelector('#empty-new')?.addEventListener('click', showNewApp);
    wireReadinessChecklist(
      root,
      appId => apps.find(app => app.id === appId),
      (appId, tab) => navigate(`/app/${encodeURIComponent(appId)}?tab=${encodeURIComponent(tab)}`),
    );
    if (new URLSearchParams(location.search).has('new')) {
      history.replaceState(null, '', '/dashboard');
      showNewApp();
    }
  } catch (e) {
    if (e.status === 401) return requireAuthRedirect();
    root.innerHTML = shell(`<section class="panel"><h2>Could not load your apps</h2><p>${esc(e.message)}</p><button class="secondary" id="retry-dash">Try again</button></section>`, 'My Apps');
    wireShell();
    document.querySelector('#retry-dash')?.addEventListener('click', dashboard);
  }
}

function appCard(a) {
  const prog = appProgress(a);
  return `<article class="app-card">
    <div class="app-card-head">
      <div class="app-title">
        <img class="app-icon" src="${a.icon_path ? bust(`/api/apps/${encodeURIComponent(a.id)}/icon`) : gif('build')}" alt="">
        <div>
          <h3>${esc(a.name)}</h3>
          <p>${esc(a.package)}</p>
        </div>
      </div>
      <span class="status ${a.verified ? '' : 'bad'}">${a.verified ? '✓ Verified' : 'Unverified'}</span>
    </div>
    <div class="app-card-progress">
      <div class="app-progress-meta">
        <span>Setup progress</span>
        <div class="readiness-meta-actions">
          <strong>${prog.doneCount}/${prog.total}</strong>
          <button type="button" class="readiness-view" aria-label="View ${esc(a.name)} setup checklist" aria-haspopup="dialog" data-readiness-app="${esc(a.id)}" data-readiness-toggle>View ›</button>
        </div>
      </div>
      <div class="quest-bar readiness-bar" role="progressbar" aria-label="Setup progress" aria-valuemin="0" aria-valuemax="${prog.total}" aria-valuenow="${prog.doneCount}"><i style="width:${prog.pct}%"></i></div>
      ${!a.verified ? `<p class="app-verify-hint">Host <code>${esc(a.verify_file)}</code> at your website root to verify.</p>` : ''}
    </div>
    <div class="card-actions">
      <a class="button secondary" href="/app/${encodeURIComponent(a.id)}">Open app</a>
      <a class="button" href="/app/${encodeURIComponent(a.id)}?tab=Build">Build locally</a>
    </div>
  </article>`;
}

// ── New App 3-Step Wizard ───────────────────────────────────────────────────
function showNewApp() {
  document.querySelector('.layout')?.classList.remove('mobile-nav-open');
  if (document.querySelector('#new-app-form')) return;
  const modal = document.createElement('div');
  modal.className = 'modal-backdrop';
  modal.innerHTML = `<form class="panel modal app-wizard" id="new-app-form">
    <button class="icon-btn close-modal" type="button" aria-label="Close">${icons.close}</button>
    <div class="wizard-progress-head"><span id="wizard-step-label">STEP 1 OF 3</span><div class="wizard-progress"><i id="wizard-progress-fill"></i></div></div>
    <section class="wizard-slide" data-wizard-step="0">
      <div class="eyebrow">Start with the basics</div>
      <h2>Name your app</h2>
      <p>This is the name users will see on their phones.</p>
      <div class="field"><label for="new-app-name">App name</label><input id="new-app-name" name="name" required maxlength="100" placeholder="My Website"></div>
    </section>
    <section class="wizard-slide" data-wizard-step="1" hidden>
      <div class="eyebrow">Connect your website</div>
      <h2>Where should the app go?</h2>
      <p>A-LEX will use your site’s title, description, and available artwork as starting defaults.</p>
      <div class="field"><label for="new-app-url">Website URL</label><input id="new-app-url" name="url" type="url" required placeholder="https://example.com"></div>
    </section>
    <section class="wizard-slide" data-wizard-step="2" hidden>
      <div class="eyebrow">Almost there</div>
      <h2>Choose an Android ID</h2>
      <p>Use a unique reverse-domain package name, for example <code>com.example.mysite</code>.</p>
      <div class="field"><label for="new-app-package">Android package</label><input id="new-app-package" name="package" required placeholder="com.example.myapp"></div>
      <div class="wizard-review"><span>APP NAME <b data-review="name">—</b></span><span>WEBSITE <b data-review="url">—</b></span></div>
    </section>
    <div class="form-error" id="wizard-error" role="status" aria-live="polite"></div>
    <div class="wizard-actions">
      <button class="secondary" type="button" id="wizard-back" hidden>← Back</button>
      <button type="button" id="wizard-next">Next →</button>
      <button type="submit" id="wizard-create" hidden>Create app</button>
    </div>
  </form>`;
  document.body.append(modal);
  const form = modal.querySelector('#new-app-form');
  const steps = [...form.querySelectorAll('[data-wizard-step]')];
  const back = form.querySelector('#wizard-back');
  const next = form.querySelector('#wizard-next');
  const create = form.querySelector('#wizard-create');
  const error = form.querySelector('#wizard-error');
  let current = 0;

  const paint = () => {
    steps.forEach((step, index) => { step.hidden = index !== current; });
    form.querySelector('#wizard-step-label').textContent = `STEP ${current + 1} OF ${steps.length}`;
    form.querySelector('#wizard-progress-fill').style.width = `${((current + 1) / steps.length) * 100}%`;
    back.hidden = current === 0;
    next.hidden = current === steps.length - 1;
    create.hidden = current !== steps.length - 1;
    error.textContent = '';
    form.querySelector(`[data-wizard-step="${current}"] input`)?.focus({ preventScroll: true });
  };

  const updateReview = () => {
    form.querySelector('[data-review="name"]').textContent = form.elements.name.value || '—';
    form.querySelector('[data-review="url"]').textContent = form.elements.url.value || '—';
  };

  form.querySelector('.close-modal').onclick = () => modal.remove();
  modal.onclick = event => { if (event.target === modal) modal.remove(); };
  back.onclick = () => { if (current > 0) { current--; paint(); } };
  next.onclick = () => {
    const input = steps[current].querySelector('input');
    if (input && !input.reportValidity()) return;
    if (current < steps.length - 1) { current++; updateReview(); paint(); }
  };
  form.addEventListener('input', updateReview);
  form.addEventListener('keydown', event => {
    if (event.key === 'Enter' && event.target.tagName !== 'TEXTAREA') {
      event.preventDefault();
      if (current < steps.length - 1) next.click();
      else create.click();
    }
  });
  form.onsubmit = async event => {
    event.preventDefault();
    if (current !== steps.length - 1) return;
    const data = new FormData(form);
    setBtnLoading(create, true);
    error.textContent = '';
    try {
      const result = await post('/apps', { name: data.get('name'), url: data.get('url'), package: data.get('package') });
      state.apps = null;
      modal.remove();
      haptic(14);
      navigate(`/app/${encodeURIComponent(result.id)}?tab=Verification`);
    } catch (err) {
      setBtnLoading(create, false);
      error.textContent = err.message;
    }
  };
  paint();
}

// ── App Editor Page ─────────────────────────────────────────────────────────
async function appPage(id) {
  if (!state.user) return requireAuthRedirect();
  try {
    let siteDefaultsWarning = null;
    try {
      const result = await post(`/apps/${encodeURIComponent(id)}/site-defaults`);
      siteDefaultsWarning = result.warning || null;
    } catch (error) {
      if (error.status === 401) throw error;
      siteDefaultsWarning = `Website details could not be refreshed: ${error.message}`;
    }
    state.apps = null;
    const a = await api(`/apps/${encodeURIComponent(id)}`);
    const tabs = ['Overview', 'Verification', 'Icon', 'Splash', 'Onboarding', 'Integrations', 'Notifications', 'Offline', 'Build'];
    const requested = new URLSearchParams(location.search).get('tab');
    const initial = tabs.includes(requested) ? requested : 'Overview';
    const requestedField = new URLSearchParams(location.search).get('field');
    const requestedError = new URLSearchParams(location.search).get('settingsError');
    const prog = appProgress(a);

    clearDirty();
    root.innerHTML = shell(`
      <div class="app-breadcrumb"><a class="haptic-link back-link" href="/dashboard">← My Apps</a></div>
      <div class="page-head app-page-head">
        <div class="app-head-identity">
          <h1 id="app-head-name">${esc(a.name)}</h1>
          <p id="app-head-pkg">${esc(a.package)}</p>
        </div>
        <div class="app-quest-summary">
          <div class="quest-meta"><strong>App readiness</strong><div class="readiness-meta-actions"><span id="app-head-count">${prog.doneCount}/${prog.total}</span><button type="button" class="readiness-view" aria-label="View ${esc(a.name)} setup checklist" aria-haspopup="dialog" data-readiness-app="${esc(a.id)}" data-readiness-toggle>View ›</button></div></div>
          <div class="quest-bar readiness-bar" role="progressbar" aria-label="App setup progress" aria-valuemin="0" aria-valuemax="${prog.total}" aria-valuenow="${prog.doneCount}"><i id="app-head-bar" style="width:${prog.pct}%"></i></div>
        </div>
      </div>
      ${siteDefaultsWarning ? `<div class="inline-notice" role="status"><span class="inline-notice-icon" aria-hidden="true">!</span><span>${esc(siteDefaultsWarning)}</span></div>` : ''}
      <div class="tabs" role="tablist">
        ${tabs.map(x => `<button type="button" role="tab" class="tab ${x === initial ? 'active' : ''}" data-tab="${x}">${x}</button>`).join('')}
      </div>
      <div id="app-tab"></div>
    `, 'My Apps');
    wireShell();

    const switchTab = async nextTab => {
      if (!(await confirmDiscardIfDirty())) return;
      document.querySelectorAll('.tab').forEach(x => x.classList.toggle('active', x.dataset.tab === nextTab));
      const url = new URL(location.href);
      url.searchParams.set('tab', nextTab);
      url.searchParams.delete('field');
      url.searchParams.delete('settingsError');
      history.replaceState(null, '', url.pathname + url.search);
      renderAppTab(nextTab, a, switchTab);
    };
    wireReadinessChecklist(
      root,
      appId => appId === a.id ? a : null,
      (appId, tab) => {
        if (appId === a.id) switchTab(tab);
        else navigate(`/app/${encodeURIComponent(appId)}?tab=${encodeURIComponent(tab)}`);
      },
    );

    document.querySelectorAll('.tab').forEach(t => {
      t.onclick = () => {
        haptic(6);
        switchTab(t.dataset.tab);
      };
    });
    renderAppTab(initial, a, switchTab);
    if (requestedField) requestAnimationFrame(() => {
      showSettingsNotification({
        message: requestedError || 'Review the highlighted setting and correct its value.',
        settingsPath: requestedField,
      }, a.id, initial);
    });
  } catch (e) {
    if (e.status === 401) return requireAuthRedirect();
    root.innerHTML = shell(`<section class="panel"><h1>Could not open this app</h1><p>${esc(e.message || 'The app could not be loaded.')}</p><a class="button secondary" href="/dashboard">Back to My Apps</a></section>`, 'My Apps');
    wireShell();
  }
}

let mediaVersion = Date.now();
const bust = url => `${url}${url.includes('?') ? '&' : '?'}v=${mediaVersion}`;
const previewDeviceModels = {
  pixel: 'device-google-pixel-6-pro',
  iphone: 'device-iphone-14-pro',
  galaxy: 'device-galaxy-s8',
};

function fitPreviewDevice(device, stage, maxWidth) {
  if (!device || !stage) return;
  const size = getComputedStyle(device);
  const width = parseFloat(size.width);
  const height = parseFloat(size.height);
  if (!width || !height) return;
  const scale = Math.min(maxWidth / width, (stage.clientWidth - 24) / width, (stage.clientHeight - 10) / height);
  device.style.transform = `translateX(-50%) scale(${scale})`;
}

function syncAppHeader(a) {
  const prog = appProgress(a);
  const nameEl = document.querySelector('#app-head-name');
  const pkgEl = document.querySelector('#app-head-pkg');
  const countEl = document.querySelector('#app-head-count');
  const barEl = document.querySelector('#app-head-bar');
  if (nameEl) nameEl.textContent = a.name;
  if (pkgEl) pkgEl.textContent = a.package;
  if (countEl) countEl.textContent = `${prog.doneCount}/${prog.total}`;
  if (barEl) barEl.style.width = `${prog.pct}%`;
}

function renderAppTab(tab, a, switchTab = () => {}) {
  const el = document.querySelector('#app-tab');
  const id = encodeURIComponent(a.id);
  const offline = a.config_json?.offline || {};

  if (tab === 'Overview') {
    el.innerHTML = `
      <section class="panel">
        <h2>App details</h2>
        <p>Update the website and package information for your generated Android app.</p>
        <form id="overview">
          <div class="field"><label>App name</label><input name="name" value="${esc(a.name)}" required></div>
          <div class="field"><label>Website URL</label><input name="url" type="url" value="${esc(a.url)}" required></div>
          <div class="field"><label>Android package</label><input name="package" value="${esc(a.package)}" required></div>
          <div class="form-feedback" id="overview-feedback"></div>
          <button type="submit">Save changes</button>
        </form>
      </section>
      <section class="panel danger-zone">
        <h2>Current status &amp; danger zone</h2>
        <p>Ownership: <b class="${a.verified ? 'ok-text' : 'bad-text'}">${a.verified ? 'Verified' : 'Not verified'}</b> · APK builds run locally on your computer</p>
        <button type="button" class="danger" id="delete-app-btn">Delete app</button>
      </section>`;
  }

  if (tab === 'Verification') {
    el.innerHTML = `<section class="panel">
      <h2>Verify website ownership</h2>
      <p>Download the file, upload it to your website root, then check that it is publicly reachable.</p>
      <div class="field">
        <label>Verification file</label>
        <div class="inline">
          <code class="verify-code">${esc(a.verify_file)}</code>
          <a class="button" href="/api/apps/${id}/verification-file" download="${esc(a.verify_file)}">Download .txt file</a>
          <button type="button" class="secondary" data-copy="${esc(a.verify_file)}">Copy filename</button>
        </div>
      </div>
      <div class="field">
        <label>Exact file content</label>
        <div class="inline">
          <code class="verify-code">${esc(a.verify_token)}</code>
          <button type="button" class="secondary" data-copy="${esc(a.verify_token)}">Copy text</button>
        </div>
      </div>
      <p class="verify-url-note">Upload the downloaded file to: <b>${esc(new URL(a.url).origin)}/${esc(a.verify_file)}</b></p>
      <div class="inline" style="margin-top:16px">
        <span class="status ${a.verified ? '' : 'bad'}" id="verify-badge">${a.verified ? '✓ Ownership verified' : '✗ Not verified'}</span>
        <button id="check-now" class="secondary" type="button">Check now</button>
        <span id="verify-result" class="muted"></span>
      </div>
    </section>`;
  }

  if (tab === 'Icon') {
    const metadata = a.config_json?.site_metadata || {};
    const siteIconSelected = a.icon_path?.endsWith('customization/site-logo.png') === true;
    el.innerHTML = `<section class="panel">
      <h2>App icon</h2>
      <p>Use your site favicon as the launcher icon or upload a square PNG or JPEG. A-LEX creates all launcher sizes with Lanczos resampling.</p>
      ${metadata.icon_available ? `<div class="website-icon-card"><img src="${bust(`/api/apps/${id}/media/site-logo`)}" alt="Fetched website favicon"><span><b>Website icon found</b><small>${siteIconSelected ? 'This fetched icon is already your app icon.' : 'A-LEX downloaded this icon from your website.'}</small></span><button type="button" class="secondary" id="use-site-icon" ${siteIconSelected ? 'disabled' : ''}>${siteIconSelected ? 'Selected' : 'Use as app icon'}</button></div>` : ''}
      <form id="icon-form">
        <div class="field"><input type="file" name="icon" accept="image/png,image/jpeg" required></div>
        <div class="form-feedback" id="icon-feedback"></div>
        <button type="submit">Upload icon</button>
      </form>
      <div class="feature-grid" id="icon-previews" style="margin-top:22px">
        ${[48, 72, 96, 144, 192].map((size, i) => `<div class="panel icon-density-card"><canvas data-size="${size}" width="${size}" height="${size}" style="width:72px;height:72px"></canvas><p>${['mdpi', 'hdpi', 'xhdpi', 'xxhdpi', 'xxxhdpi'][i]} · ${size}px</p></div>`).join('')}
      </div>
    </section>`;
  }

  if (tab === 'Splash') {
    const splash = a.config_json?.splash || {};
    const metadata = a.config_json?.site_metadata || {};
    const source = splash.image_source || 'upload';
    const imageEnabled = splash.image === true;
    const imageUrl = bust(source === 'site-logo' ? `/api/apps/${id}/media/site-logo` : source === 'site-hero' ? `/api/apps/${id}/media/site-hero` : `/api/apps/${id}/media/splash`);
    el.innerHTML = `<section class="panel">
      <header class="splash-heading">
        <span class="splash-heading-icon">${icons.sparkles}</span>
        <div><span class="splash-eyebrow">FIRST IMPRESSION</span><h2>Design your splash screen</h2><p>Choose a background, add your site branding, and check the phone preview before saving.</p></div>
      </header>
      <div class="splash-editor-layout">
        <div class="splash-steps">
          <section class="splash-step-card">
            <div class="splash-step-title"><span>01</span><div><h3>Choose a background</h3><p>Pick an image or keep a simple color screen.</p></div></div>
            <div class="field"><label for="splash-source">Image source</label><select id="splash-source" name="image_source"><option value="upload" ${source === 'upload' ? 'selected' : ''}>Upload an image</option>${metadata.icon_available ? `<option value="site-logo" ${source === 'site-logo' ? 'selected' : ''}>Website logo or favicon</option>` : ''}${metadata.hero_available ? `<option value="site-hero" ${source === 'site-hero' ? 'selected' : ''}>Website preview image</option>` : ''}</select><small class="splash-field-help">A-LEX can use an uploaded picture or artwork already found on your website.</small></div>
            <label class="skip-setting splash-toggle"><input id="splash-image-enabled" name="image" type="checkbox" ${imageEnabled ? 'checked' : ''}><span><b>Use the selected image</b><small>Turn off for a clean, solid-color background.</small></span></label>
            <div class="field splash-upload"><label class="upload-tile"><input id="splash-image" type="file" accept="image/png,image/jpeg,image/webp"><span class="upload-plus">＋</span><strong>Choose splash image</strong><small>PNG, JPG or WebP · up to 10 MB</small></label></div>
          </section>
          <section class="splash-step-card">
            <div class="splash-step-title"><span>02</span><div><h3>Add your branding</h3><p>These details are taken from your website.</p></div></div>
            <label class="skip-setting splash-toggle"><input id="splash-show-icon" name="show_site_icon" type="checkbox" ${splash.show_site_icon === true ? 'checked' : ''} ${metadata.icon_available ? '' : 'disabled'}><span><b>Show your website icon</b><small>${metadata.icon_available ? 'Places your favicon in the center of the screen.' : 'No website icon found. Refresh website details to check again.'}</small></span></label>
            <label class="skip-setting splash-toggle"><input id="splash-show-text" name="show_text" type="checkbox" ${splash.show_text === true ? 'checked' : ''}><span><b>Show your website name</b><small>Displays “${esc(metadata.title || a.name)}” near the bottom.</small></span></label>
          </section>
          <section class="splash-step-card splash-timing-card">
            <div class="splash-step-title"><span>03</span><div><h3>Set the timing</h3><p>How long the splash appears before your website opens.</p></div></div>
            <div class="field splash-duration-field"><label for="duration">Time on screen <strong id="duration-label">${(Number(splash.duration || 2200) / 1000).toFixed(2).replace(/0+$/, '').replace(/\.$/, '')} seconds</strong></label><input id="duration" name="duration" type="range" min="1000" max="5000" step="100" value="${splash.duration || 2200}"><div class="range-ends"><span>1 second</span><span>5 seconds</span></div></div>
          </section>
        </div>
        <aside class="splash-preview-column">
          <div class="splash-preview-card">
            <div class="splash-preview-heading"><span class="preview-kicker">LIVE PREVIEW</span><span class="splash-live-dot">Updates as you edit</span></div>
            <div class="splash-preview-toolbar"><label for="splash-preview-device">Device</label><select id="splash-preview-device" aria-label="Splash preview phone model"><option value="pixel">Google Pixel 6 Pro</option><option value="iphone">iPhone 14 Pro</option><option value="galaxy">Samsung Galaxy S8</option></select></div>
            <div class="splash-preview-stage device-preview-stage" id="splash-preview-stage">
              <div class="device device-google-pixel-6-pro device-preview-device" id="splash-preview-frame">
                <div class="device-frame"><div class="device-screen"><div class="splash-device ${imageEnabled ? 'has-image' : 'solid-background'}"><img id="splash-preview-image" class="${imageEnabled ? '' : 'hidden'} ${source === 'site-logo' ? 'splash-image-contain' : ''}" src="${imageEnabled ? imageUrl : gif('splash')}" alt="Splash screen preview">${splash.show_site_icon && metadata.icon_available ? `<img class="splash-device-icon" id="splash-preview-icon" src="${bust(`/api/apps/${id}/media/site-logo`)}" alt="">` : ''}<span class="${splash.show_text ? '' : 'hidden'}" id="splash-preview-title">${esc(metadata.title || a.name)}</span></div></div></div>
                <div class="device-stripe"></div><div class="device-header"></div><div class="device-sensors"></div><div class="device-btns"></div><div class="device-power"></div>
              </div>
            </div>
            <div class="splash-meta"><strong>${metadata.icon_available ? '✓ Website icon found' : 'Website icon not found'} · ${metadata.hero_available ? '✓ Preview image found' : 'No preview image'}</strong><p>${esc(metadata.description || 'Refresh website details to check its title, description, icon, and preview image.')}</p><button class="secondary" id="refresh-site-defaults" type="button">Refresh website details</button><div class="form-feedback" id="defaults-error"></div></div>
          </div>
        </aside>
      </div>
      <div class="form-feedback" id="splash-error"></div>
      <div class="splash-save-row"><span>Changes are used in your next APK build.</span><button id="save-splash" type="button">Save splash screen</button></div>
    </section>`;
  }

  if (tab === 'Onboarding') {
    const metadata = a.config_json?.site_metadata || {};
    const saved = a.config_json?.onboarding || [];
    const onboarding = saved.length ? saved : [{ title: metadata.title || a.name, description: metadata.description || 'A better way to experience our website.', layout: 'text', card_color: '#FFFFFF', card_radius: 24, card_shadow: true, card_width: 88, card_height: 78 }];
    const design = a.config_json?.onboarding_settings || {};
    const color = (value, fallback) => /^#[0-9a-f]{6}$/i.test(value || '') ? value : fallback;
    el.innerHTML = `<section class="panel">
      <header class="onboarding-heading"><div><span class="splash-eyebrow">MAKE IT YOURS</span><h2>Build your welcome slides</h2><p>Switch phone models to compare layouts. Select text, the image, or Continue to edit; drag text and images to move them.</p></div><span class="design-badge">LIVE PREVIEW</span></header>
      <div class="onboarding-workspace onboarding-editor-layout">
        <aside class="onboarding-sidebar">
          <section class="slide-library">
            <div class="slide-library-heading"><div><h3>Your slides</h3><p>Click a slide to edit it. Drag to reorder.</p></div><span class="slide-count" id="slide-count">${onboarding.length} / 5</span></div>
            <div class="page-preset-control"><label for="slide-preset">Quick style</label><select id="slide-preset"><option value="google">Google clean</option><option value="figma">Figma playful</option><option value="editorial">Editorial</option></select><button type="button" class="secondary" id="apply-slide-preset">Apply</button></div>
            <div class="slide-editors" id="slides">${onboarding.map((s, i) => slideMarkup(s, i)).join('')}</div>
            <button type="button" class="secondary add-slide-button" id="add-slide">＋ Add slide</button>
          </section>
          <details class="onboarding-settings-details">
            <summary><span class="settings-summary-icon">${icons.settings}</span><span><b>Screen & button settings</b><small>Colors, motion, and navigation controls</small></span></summary>
            <section class="design-settings">
              <div class="design-group"><h3>Screen colors</h3><div class="design-settings-grid"><div class="field"><label>Primary color</label><div class="color-setting"><input name="primary_color" type="color" value="${color(design.primary_color, '#5B4DFF')}"><span>Main brand accent</span></div></div><div class="field"><label>Secondary color</label><div class="color-setting"><input name="secondary_color" type="color" value="${color(design.secondary_color, '#475569')}"><span>Supporting accent</span></div></div><div class="field"><label>Screen background</label><div class="color-setting"><input name="background" type="color" value="${color(design.background, '#FAF9FF')}"><span>Fallback behind each slide</span></div></div><div class="field onboarding-background-setting"><label>Screen background image</label><div class="onboarding-background-actions"><label class="slide-image-picker onboarding-background-picker"><input id="onboarding-background-upload" name="background_image_upload" type="file" accept="image/png,image/jpeg,image/webp"><span>＋</span><span><b id="onboarding-background-label">${design.background_image === true ? 'Replace background image' : 'Add a background image'}</b><small>Optional image behind all onboarding slides</small></span></label><button type="button" class="secondary" id="remove-onboarding-background" ${design.background_image === true ? '' : 'disabled'}>Remove</button></div><input type="checkbox" name="background_image" ${design.background_image === true ? 'checked' : ''} hidden></div></div></div>
              <div class="design-group"><h3>Slide transition</h3><div class="field"><label for="slide-transition">How slides switch</label><select id="slide-transition" name="slide_transition"><option value="cards" ${!design.slide_transition || design.slide_transition === 'cards' ? 'selected' : ''}>Cards</option><option value="fade" ${design.slide_transition === 'fade' ? 'selected' : ''}>Fade</option><option value="slide" ${design.slide_transition === 'slide' ? 'selected' : ''}>Slide</option><option value="zoom" ${design.slide_transition === 'zoom' ? 'selected' : ''}>Zoom</option><option value="flip" ${design.slide_transition === 'flip' ? 'selected' : ''}>Flip</option><option value="rotate" ${design.slide_transition === 'rotate' ? 'selected' : ''}>Rotate</option><option value="rise" ${design.slide_transition === 'rise' ? 'selected' : ''}>Rise</option></select><small class="splash-field-help">Pick one of seven motion styles for your published app.</small></div></div>
              <div class="design-group"><h3>Continue button</h3><div class="design-settings-grid"><div class="field"><label>Button color</label><select name="button_color_source"><option value="primary" ${!design.button_color_source || design.button_color_source === 'primary' ? 'selected' : ''}>Primary color</option><option value="secondary" ${design.button_color_source === 'secondary' ? 'selected' : ''}>Secondary color</option><option value="custom" ${design.button_color_source === 'custom' ? 'selected' : ''}>Custom color</option></select></div><div class="field custom-button-color" ${design.button_color_source === 'custom' ? '' : 'hidden'}><label>Custom button color</label><div class="color-setting"><input name="button_color" type="color" value="${color(design.button_color, '#5B4DFF')}"><span>Button fill / outline</span></div></div><div class="field"><label>Button text color</label><div class="color-setting"><input name="button_text_color" type="color" value="${color(design.button_text_color, '#FFFFFF')}"><span>Used on solid buttons</span></div></div><div class="field"><label>Button style</label><select name="button_style"><option value="filled" ${!design.button_style || design.button_style === 'filled' ? 'selected' : ''}>Solid</option><option value="outline" ${design.button_style === 'outline' ? 'selected' : ''}>Outline</option><option value="text" ${design.button_style === 'text' ? 'selected' : ''}>Text only</option></select></div><div class="field"><label>Corner radius · <span data-range-label="button_radius">${design.button_radius ?? 10}px</span></label><input name="button_radius" type="range" min="0" max="28" value="${design.button_radius ?? 10}"></div><div class="field"><label>Button width · <span data-range-label="button_width">${design.button_width || 66}%</span></label><input name="button_width" type="range" min="25" max="100" value="${design.button_width || 66}"></div><div class="field"><label>Text size · <span data-range-label="button_text_size">${design.button_text_size || 14}px</span></label><input name="button_text_size" type="range" min="10" max="24" value="${design.button_text_size || 14}"></div><div class="field"><label>Continue label</label><input name="button_label" maxlength="32" value="${esc(design.button_label || 'Continue')}"></div><div class="field"><label>Final label</label><input name="finish_label" maxlength="32" value="${esc(design.finish_label || 'Get started')}"></div></div><div class="button-position-controls"><label>Horizontal <input id="button-x" type="range" min="4" max="96" value="${design.button_x ?? 50}"></label><label>Vertical <input id="button-y" type="range" min="8" max="94" value="${design.button_y ?? (design.button_placement === 'top' ? 14 : 88)}"></label></div></div>
              <div class="design-group"><h3>Navigation</h3><label class="skip-setting"><input name="use_cards" type="checkbox" ${design.use_cards === false ? '' : 'checked'}><span><b>Show a card behind slide content</b><small>Turn this off for an edge-to-edge design. Card size and shape are set per slide.</small></span></label><label class="skip-setting"><input name="show_skip" type="checkbox" ${design.show_skip === false ? '' : 'checked'}><span><b>Show “Skip”</b><small>Let users jump straight to the website.</small></span></label><label class="skip-setting"><input name="show_once" type="checkbox" ${design.show_once === false ? '' : 'checked'}><span><b>Show onboarding only once</b><small>When off, show it every time the app opens.</small></span></label></div>
              <input name="button_x" type="hidden" value="${design.button_x ?? 50}"><input name="button_y" type="hidden" value="${design.button_y ?? (design.button_placement === 'top' ? 14 : 88)}">
            </section>
          </details>
        </aside>
        <section class="onboarding-preview-panel" id="preview-panel">
          <div class="preview-toolbar"><p><b>Preview canvas</b><span>Select text, image, or Continue to edit · drag to move</span></p><div><label class="device-picker-label" for="preview-device">Device</label><select id="preview-device" aria-label="Preview phone model"><option value="pixel">Google Pixel 6 Pro</option><option value="iphone">iPhone 14 Pro</option><option value="galaxy">Samsung Galaxy S8</option></select><button type="button" class="secondary" id="add-preview-text">＋ Add text</button><button type="button" class="secondary" id="expand-preview" aria-expanded="false">⛶ Full screen</button></div></div>
          <div class="device-preview-stage" id="device-preview-stage">
          <div class="device device-google-pixel-6-pro device-preview-device" id="onboarding-device">
            <div class="device-frame">
              <div class="device-screen">
                <div class="onboarding-phone" id="onboarding-phone">
                  <div class="phone-status"><span>9:41</span><span>●●● ◒</span></div>
                  <div class="phone-canvas"><div class="phone-slide transition-cards" id="phone-slide"></div></div>
                  <div class="phone-dots" id="phone-dots"></div>
                  <div class="phone-footer"><span id="preview-step">01 / 01</span></div>
                  <button type="button" class="phone-skip" id="phone-skip">Skip</button>
                  <div class="phone-actions" id="phone-actions"><button type="button" class="phone-next" id="preview-next">Continue&nbsp; →</button></div>
                  <div class="phone-home-indicator"></div>
                </div>
              </div>
            </div>
            <div class="device-stripe"></div><div class="device-header"></div><div class="device-sensors"></div>
            <div class="device-btns"></div><div class="device-power"></div>
          </div>
          </div>
          <div class="preview-controls"><button type="button" class="secondary" id="preview-prev" aria-label="Previous slide">←</button><span id="preview-caption">Slide preview</span><button type="button" class="secondary" id="preview-forward" aria-label="Next slide">→</button></div>
          <div class="editor-hint"><span aria-hidden="true">ⓘ</span><span><b>Quick tip</b> Select text, the image, or Continue to edit it. Drag text or artwork to position it. Use <b>＋ Add text</b> for another text layer.</span></div>
        </section>
      </div>
      <div class="text-inspector" id="text-inspector" hidden>
        <div class="text-inspector-heading"><div><span class="inspector-eyebrow" data-inspector-eyebrow>PREVIEW EDITOR</span><strong data-inspector-title>Heading</strong></div><button type="button" class="icon-button" data-inspector-close aria-label="Close preview editor">×</button></div>
        <section class="inspector-pane" data-inspector-pane="text">
          <label class="inspector-text-field">Text<textarea data-inspector-text rows="2" maxlength="240"></textarea></label>
          <div class="inspector-style-grid"><label>Text size <span data-inspector-size-label></span><input data-inspector-size type="range" min="10" max="48"></label><label>Color<input data-inspector-color type="color"></label></div>
          <div class="inspector-style-grid"><label>Alignment<select data-inspector-align><option value="left">Left</option><option value="center">Center</option><option value="right">Right</option></select></label><label class="inspector-bold"><input data-inspector-bold type="checkbox"><span>Bold</span></label></div>
          <div class="inspector-position-grid"><label>Horizontal<input data-inspector-x type="range" min="4" max="96"></label><label>Vertical<input data-inspector-y type="range" min="4" max="96"></label></div>
          <button type="button" class="secondary inspector-delete" data-inspector-delete hidden>Remove text layer</button>
        </section>
        <section class="inspector-pane" data-inspector-pane="button" hidden>
          <label class="inspector-text-field">Button label<input data-button-label maxlength="32"></label>
          <div class="inspector-style-grid"><label>Style<select data-button-style><option value="filled">Solid</option><option value="outline">Outline</option><option value="text">Text only</option></select></label><label>Button color<input data-button-color type="color"></label></div>
          <div class="inspector-style-grid"><label>Text color<input data-button-text-color type="color"></label><label>Width <span data-button-width-label></span><input data-button-width type="range" min="25" max="100"></label></div>
          <div class="inspector-style-grid"><label>Text size <span data-button-size-label></span><input data-button-size type="range" min="10" max="24"></label><label>Corner radius <span data-button-radius-label></span><input data-button-radius type="range" min="0" max="28"></label></div>
          <div class="inspector-position-grid"><label>Horizontal<input data-button-x type="range" min="4" max="96"></label><label>Vertical<input data-button-y type="range" min="8" max="94"></label></div>
        </section>
        <section class="inspector-pane" data-inspector-pane="image" hidden>
          <p class="inspector-help">Drag the image in the preview to reframe it, or fine-tune its crop here.</p>
          <button type="button" class="secondary inspector-image-upload" data-image-choose>Replace image</button>
          <label class="inspector-text-field">Image fit<select data-image-fit><option value="cover">Fill frame · crop edges</option><option value="contain">Fit whole image</option><option value="fill">Stretch to frame</option></select></label>
          <div class="inspector-position-grid"><label>Horizontal focus <span data-image-x-label></span><input data-image-x type="range" min="0" max="100"></label><label>Vertical focus <span data-image-y-label></span><input data-image-y type="range" min="0" max="100"></label></div>
          <p class="inspector-help" data-image-fit-help hidden>Positioning is unavailable when the image is stretched to fill.</p>
        </section>
      </div>
      <div class="inline slide-actions"><button type="button" id="save-slides">Save onboarding design</button></div>
      <div class="form-feedback" id="slides-error"></div>
    </section>`;
  }

  if (tab === 'Integrations') {
    const integrations = a.config_json?.integrations || {};
    const close = integrations.onboarding_close || {};
    const background = integrations.background || {};
    const headersText = value => JSON.stringify(value && typeof value === 'object' && !Array.isArray(value) ? value : {}, null, 2);
    const methodOptions = selected => ['POST', 'GET', 'PUT', 'DELETE'].map(method =>
      `<option value="${method}" ${selected === method ? 'selected' : ''}>${method}</option>`).join('');
    el.innerHTML = `<section class="panel integrations-panel">
      <header class="splash-heading"><span class="splash-heading-icon">${icons.settings}</span><div><span class="splash-eyebrow">APP OWNER SETTINGS</span><h2>API & background work</h2><p>Configure optional requests made by this APK. These settings are saved with this app.</p></div></header>
      <form id="integrations-form">
        <section class="integration-card">
          <label class="skip-setting"><input type="checkbox" name="close_enabled" ${close.enabled === true ? 'checked' : ''}><span><b>Call an API when onboarding closes</b><small>Queue a request when the user finishes or skips onboarding.</small></span></label>
          <div class="integration-fields">
            <div class="field"><label>HTTPS endpoint</label><input name="close_endpoint" type="url" maxlength="2048" value="${esc(close.endpoint || '')}" placeholder="https://api.example.com/onboarding/closed"></div>
            <div class="inline-fields"><div class="field"><label>Method</label><select name="close_method">${methodOptions(close.method || 'POST')}</select></div><div class="field"><label>Send when</label><select name="close_trigger"><option value="both" ${!close.trigger || close.trigger === 'both' ? 'selected' : ''}>Finish or Skip</option><option value="finish" ${close.trigger === 'finish' ? 'selected' : ''}>Finish only</option><option value="skip" ${close.trigger === 'skip' ? 'selected' : ''}>Skip only</option></select></div></div>
            <div class="field"><label>Headers · JSON object</label><textarea name="close_headers" rows="3" maxlength="2048">${esc(headersText(close.headers))}</textarea></div>
            <div class="field"><label>JSON body (optional)</label><textarea name="close_body" rows="3" maxlength="4096" placeholder='{"event":"onboarding_closed"}'>${esc(close.body || '')}</textarea></div>
          </div>
        </section>
        <section class="integration-card">
          <label class="skip-setting"><input type="checkbox" name="background_enabled" ${background.enabled === true ? 'checked' : ''}><span><b>Run a periodic background API request</b><small>Android WorkManager runs this only when its constraints are met.</small></span></label>
          <div class="integration-fields">
            <div class="field"><label>HTTPS endpoint</label><input name="background_endpoint" type="url" maxlength="2048" value="${esc(background.endpoint || '')}" placeholder="https://api.example.com/sync"></div>
            <div class="inline-fields"><div class="field"><label>Method</label><select name="background_method">${methodOptions(background.method || 'POST')}</select></div><div class="field"><label>Interval</label><select name="background_interval"><option value="15" ${Number(background.interval_minutes || 60) === 15 ? 'selected' : ''}>Every 15 minutes (minimum)</option><option value="30" ${Number(background.interval_minutes || 60) === 30 ? 'selected' : ''}>Every 30 minutes</option><option value="60" ${!background.interval_minutes || Number(background.interval_minutes) === 60 ? 'selected' : ''}>Every hour</option><option value="360" ${Number(background.interval_minutes) === 360 ? 'selected' : ''}>Every 6 hours</option><option value="720" ${Number(background.interval_minutes) === 720 ? 'selected' : ''}>Every 12 hours</option><option value="1440" ${Number(background.interval_minutes) === 1440 ? 'selected' : ''}>Daily</option></select></div></div>
            <div class="field"><label>Headers · JSON object</label><textarea name="background_headers" rows="3" maxlength="2048">${esc(headersText(background.headers))}</textarea></div>
            <div class="field"><label>JSON body (optional)</label><textarea name="background_body" rows="3" maxlength="4096" placeholder='{"event":"periodic_sync"}'>${esc(background.body || '')}</textarea></div>
            <label class="skip-setting"><input type="checkbox" name="background_wifi" ${background.wifi_only === true ? 'checked' : ''}><span><b>Unmetered network only</b><small>Android often treats Wi-Fi as unmetered; it may also allow other unmetered networks.</small></span></label>
            <label class="skip-setting"><input type="checkbox" name="background_charging" ${background.charging === true ? 'checked' : ''}><span><b>Only while charging</b><small>Android may delay work further to preserve battery.</small></span></label>
          </div>
        </section>
        <p class="integration-warning"><b>Security note:</b> Any endpoint, body, or headers compiled into an APK can be extracted. Do not put privileged server secrets in these fields. Background work is best-effort and may be delayed by Android.</p>
        <div class="form-feedback" id="integrations-feedback"></div>
        <button type="submit" id="save-integrations">Save integrations</button>
      </form>
    </section>`;
  }

  if (tab === 'Notifications') {
    const configured = a.config_json?.notifications?.configured === true;
    el.innerHTML = `<section class="panel">
      <div class="inline" style="justify-content:space-between;margin-bottom:8px">
        <h2 style="margin:0">Push notifications</h2>
        <span class="status ${configured ? '' : 'bad'}" id="firebase-status">${configured ? '✓ Firebase connected' : 'Not configured'}</span>
      </div>
      <p>Connect Firebase Cloud Messaging by uploading your Firebase Android configuration file.</p>
      <form id="firebase-form">
        <div class="field"><label>google-services.json</label><input type="file" name="firebase" accept=".json,application/json" required></div>
        <div class="form-feedback" id="firebase-feedback"></div>
        <button class="secondary" type="submit">Save configuration</button>
      </form>
      <h3 style="margin-top:26px">Send a test notification</h3>
      <div class="field"><label>Title</label><input placeholder="A-LEX test notification" disabled></div>
      <div class="field"><label>Message</label><input placeholder="Your app is connected" disabled></div>
      <button class="secondary" disabled title="Server-side test delivery requires Firebase service-account credentials">Test push (credentials required)</button>
      <p>Push delivery requires a Firebase service account for server-side message sending. This dashboard configures the Android client; send a test message through the Firebase console.</p>
    </section>`;
  }

  if (tab === 'Build') {
    el.innerHTML = `<section class="panel">
      <h2>Build on your computer</h2>
      ${!a.verified ? `<div class="inline-notice" style="margin:8px 0 18px"><span class="inline-notice-icon" aria-hidden="true">${icons.shieldAlert}</span><span>Verify domain ownership first — <code>alex build</code> will reject unverified apps.</span><button type="button" class="haptic-link inline-notice-link" id="go-verify-tab" style="background:transparent">Go to Verification →</button></div>` : ''}
      <p>A-LEX sends your verified app configuration and assets to the CLI over HTTPS. App builds and signing keys remain on your computer.</p>
      <ol>
        <li>Install the A-LEX CLI; its API server URL is already included.</li>
        <li>Run <code>alex login</code>, then choose which platform to build:</li>
      </ol>
      <div class="field"><label for="build-platform">Build target</label><select id="build-platform"><option value="android">Android APK</option><option value="ios">iOS app</option></select></div>
      <label class="skip-setting build-emulator-option"><input type="checkbox" id="build-emulator"><span><b>Test on an Android emulator after building</b><small>Optional. A-LEX starts an available emulator, installs the APK, and opens your app. If needed, install Android Emulator and create a device in Android Studio; the APK builds without an emulator.</small></span></label>
      <div class="inline"><code class="verify-code" id="build-command">alex build --platform android --app-id ${esc(a.id)}</code><button type="button" class="secondary" id="copy-build-command" data-copy="alex build --platform android --app-id ${esc(a.id)}">Copy command</button></div>
      <p class="muted" id="build-platform-help" style="margin-top:14px">Builds a signed APK. The first build installs the required Android tools after you accept the SDK license.</p>
    </section>`;
    const target = el.querySelector('#build-platform');
    const command = el.querySelector('#build-command');
    const copyButton = el.querySelector('#copy-build-command');
    const help = el.querySelector('#build-platform-help');
    const emulator = el.querySelector('#build-emulator');
    const updateBuildCommand = () => {
      const platform = target.value;
      emulator.disabled = platform !== 'android';
      const value = `alex build --platform ${platform} --app-id ${a.id}${platform === 'android' && emulator.checked ? ' --emulator' : ''}`;
      command.textContent = value;
      copyButton.dataset.copy = value;
      help.textContent = platform === 'ios'
        ? 'Generates a basic WebView Xcode project; a development-signed IPA requires macOS, Xcode, and Apple signing setup.'
        : emulator.checked
          ? 'Builds a signed APK, then installs and opens it on an available Android emulator. Emulator setup is optional.'
          : 'Builds a signed APK. The first build installs the required Android tools after you accept the SDK license.';
    };
    target.addEventListener('change', updateBuildCommand);
    emulator.addEventListener('change', updateBuildCommand);
  }

  if (tab === 'Offline') {
    el.innerHTML = `<section class="panel">
      <h2>Offline experience</h2>
      <p>Bundle a static site from GitHub or upload a ZIP. A-LEX loads it automatically when the device loses internet, then returns to your live website when it reconnects.</p>
      <div class="offline-state" id="offline-state"><span class="status">${esc((offline.source || 'fallback').toUpperCase())} SOURCE</span><span class="muted">Built into the next APK</span></div>
      <form id="github-offline-form">
        <h3>GitHub static site</h3>
        <div class="field"><label>Repository URL</label><input name="repository" type="url" required value="${esc(offline.repository || '')}" placeholder="https://github.com/owner/site"></div>
        <div class="inline-fields"><div class="field"><label>Branch or tag</label><input name="branch" value="${esc(offline.branch || 'main')}" maxlength="200"></div><div class="field"><label>Site folder (optional)</label><input name="directory" value="${esc(offline.directory || '')}" placeholder="dist or docs"></div></div>
        <div class="field"><label>GitHub fine-grained token ${a.github_token_set ? '(saved securely)' : '(needed only for private repositories)'}</label><input name="github_token" type="password" autocomplete="new-password" placeholder="${a.github_token_set ? 'Leave blank to keep saved token' : 'Optional for public repositories'}"></div>
        <div class="form-feedback"></div>
        <div class="inline"><button type="submit">Save GitHub source</button>${a.github_token_set ? '<button type="button" class="danger" id="clear-github-token">Remove saved token</button>' : ''}</div>
      </form>
      <form id="offline-zip-form">
        <h3>Use files from your computer</h3>
        <p>Upload a ZIP containing a static site and an <code>index.html</code>. Maximum archive size: 50 MB.</p>
        <div class="field"><label>Static site ZIP</label><input type="file" name="site" accept=".zip,application/zip" required></div>
        <div class="form-feedback"></div>
        <button class="secondary" type="submit">Upload and use ZIP</button>
      </form>
      <form id="offline-fallback-form">
        <h3>Custom offline fallback</h3>
        <p>Use a lightweight branded message instead of a bundled site.</p>
        <div class="field"><label>Title</label><input name="title" maxlength="100" value="${esc(offline.title || "You're offline")}"></div>
        <div class="field"><label>Message</label><textarea name="message" maxlength="500" rows="2">${esc(offline.message || 'Reconnect to the internet and try again.')}</textarea></div>
        <div class="form-feedback"></div>
        <button class="secondary" type="submit">Save offline fallback</button>
      </form>
      <p class="muted">Private repository tokens are encrypted before they are stored. Set <code>ALEX_GITHUB_ENCRYPTION_KEY</code> on this server first.</p>
    </section>`;
  }

  // ── Wire tab event listeners ──────────────────────────────────────────────
  el.querySelectorAll('[data-copy]').forEach(b => {
    b.onclick = async () => {
      haptic(8);
      await navigator.clipboard.writeText(b.dataset.copy);
      const prev = b.textContent;
      b.textContent = '✓ Copied';
      setTimeout(() => { b.textContent = prev; }, 1600);
    };
  });

  el.querySelector('#go-verify-tab')?.addEventListener('click', () => switchTab('Verification'));

  const overviewForm = el.querySelector('#overview');
  const overviewSaveBtn = overviewForm?.querySelector('button[type=submit]');
  overviewForm?.addEventListener('input', () => markDirty(overviewSaveBtn));

  overviewForm?.addEventListener('submit', async e => {
    e.preventDefault();
    const btn = overviewSaveBtn;
    const fb = el.querySelector('#overview-feedback');
    const f = new FormData(e.target);
    setBtnLoading(btn, true);
    fb.textContent = '';
    try {
      await api(`/apps/${id}`, { method: 'PATCH', body: JSON.stringify({ name: f.get('name'), url: f.get('url'), package: f.get('package') }) });
      a.name = f.get('name'); a.url = f.get('url'); a.package = f.get('package');
      state.apps = null;
      syncAppHeader(a);
      clearDirty(btn);
      haptic(12);
      fb.className = 'form-feedback ok';
      fb.textContent = 'Saved changes.';
    } catch (err) {
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
    } finally {
      setBtnLoading(btn, false);
    }
  });

  el.querySelector('#delete-app-btn')?.addEventListener('click', async () => {
    const ok = await confirmDialog({
      title: `Delete ${a.name}?`,
      message: 'This permanently removes the app configuration from your account. Local APKs and keystores on your computer are not affected.',
      confirmLabel: 'Delete app',
      danger: true,
    });
    if (!ok) return;
    try {
      await api(`/apps/${id}`, { method: 'DELETE' });
      state.apps = null;
      navigate('/dashboard', { replace: true });
    } catch (err) {
      if (err.status === 401) return requireAuthRedirect();
    }
  });

  el.querySelector('#check-now')?.addEventListener('click', async e => {
    const btn = e.currentTarget;
    const out = el.querySelector('#verify-result');
    setBtnLoading(btn, true);
    out.textContent = '';
    try {
      const r = await post(`/apps/${id}/verify`);
      if (r.verified) {
        a.verified = true;
        state.apps = null;
        syncAppHeader(a);
        const badge = el.querySelector('#verify-badge');
        badge.className = 'status';
        badge.textContent = '✓ Ownership verified';
        out.textContent = 'Verified! You are ready to build.';
        out.style.color = 'var(--green)';
        celebrate();
      } else {
        out.textContent = 'File not found or content did not match.';
        out.style.color = 'var(--red)';
      }
    } catch (err) {
      out.textContent = err.message;
      out.style.color = 'var(--red)';
    } finally {
      setBtnLoading(btn, false);
    }
  });

  const drawIconPreviews = src => {
    const image = new Image();
    image.onload = () => el.querySelectorAll('#icon-previews canvas').forEach(canvas => {
      const size = Number(canvas.dataset.size);
      const crop = Math.min(image.naturalWidth, image.naturalHeight);
      const x = (image.naturalWidth - crop) / 2;
      const y = (image.naturalHeight - crop) / 2;
      canvas.width = size; canvas.height = size;
      canvas.getContext('2d').drawImage(image, x, y, crop, crop, 0, 0, size, size);
    });
    image.src = src;
  };
  if (tab === 'Icon' && a.icon_path) {
    drawIconPreviews(bust(`/api/apps/${id}/icon`));
  }

  el.querySelector('#icon-form')?.addEventListener('submit', async e => {
    e.preventDefault();
    const btn = e.target.querySelector('button[type=submit]');
    const fb = el.querySelector('#icon-feedback');
    setBtnLoading(btn, true);
    try {
      await post(`/apps/${id}/icon`, new FormData(e.target));
      a.icon_path = 'mysql:icon.png';
      mediaVersion = Date.now();
      state.apps = null;
      syncAppHeader(a);
      drawIconPreviews(bust(`/api/apps/${id}/icon`));
      haptic(12);
      fb.className = 'form-feedback ok';
      fb.textContent = 'App icon uploaded.';
    } catch (err) {
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Icon');
    } finally {
      setBtnLoading(btn, false);
    }
  });

  el.querySelector('#use-site-icon')?.addEventListener('click', async e => {
    const btn = e.currentTarget;
    const fb = el.querySelector('#icon-feedback');
    setBtnLoading(btn, true);
    try {
      await post(`/apps/${id}/icon/use-site`);
      a.icon_path = 'mysql:customization/site-logo.png';
      mediaVersion = Date.now();
      state.apps = null;
      syncAppHeader(a);
      drawIconPreviews(bust(`/api/apps/${id}/icon`));
      haptic(12);
      fb.className = 'form-feedback ok';
      fb.textContent = 'Website favicon selected as the app icon.';
    } catch (err) {
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Icon');
    } finally {
      setBtnLoading(btn, false);
    }
  });

  el.querySelector('#icon-form [name=icon]')?.addEventListener('change', e => {
    const file = e.target.files[0];
    if (file) drawIconPreviews(URL.createObjectURL(file));
  });

  // Splash tab logic
  const splashInput = el.querySelector('#splash-image');
  const splashSource = el.querySelector('#splash-source');
  const splashPreview = el.querySelector('#splash-preview-image');
  const splashPreviewFrame = el.querySelector('#splash-preview-frame');
  const splashPreviewStage = el.querySelector('#splash-preview-stage');
  const splashDevicePicker = el.querySelector('#splash-preview-device');
  const setSplashPreviewDevice = () => {
    const model = previewDeviceModels[splashDevicePicker?.value] ? splashDevicePicker.value : 'pixel';
    splashPreviewFrame.className = `device ${previewDeviceModels[model]} device-preview-device`;
    fitPreviewDevice(splashPreviewFrame, splashPreviewStage, 204);
  };
  if (tab === 'Splash' && splashPreviewFrame && splashDevicePicker) {
    const savedModel = localStorage.getItem('alex_splash_device');
    if (Object.hasOwn(previewDeviceModels, savedModel)) splashDevicePicker.value = savedModel;
    setSplashPreviewDevice();
    splashDevicePicker.addEventListener('change', () => {
      setSplashPreviewDevice();
      localStorage.setItem('alex_splash_device', splashDevicePicker.value);
    });
  }
  const previewSplash = () => {
    const selected = splashSource?.value || 'upload';
    const enabled = el.querySelector('#splash-image-enabled')?.checked;
    const file = splashInput?.files[0];
    const source = selected === 'site-logo' ? bust(`/api/apps/${id}/media/site-logo`) : selected === 'site-hero' ? bust(`/api/apps/${id}/media/site-hero`) : gif('splash');
    splashPreview.classList.toggle('hidden', !enabled);
    splashPreview.classList.toggle('splash-image-contain', selected === 'site-logo');
    el.querySelector('.splash-upload')?.classList.toggle('hidden', selected !== 'upload');
    if (enabled) splashPreview.src = file ? URL.createObjectURL(file) : (selected === 'upload' && a.config_json?.splash?.image ? `/api/apps/${id}/media/splash` : source);
    const showIcon = el.querySelector('#splash-show-icon')?.checked;
    el.querySelector('.splash-device')?.classList.toggle('solid-background', !enabled);
    el.querySelector('.splash-device')?.classList.toggle('has-image', enabled);
    let icon = el.querySelector('#splash-preview-icon');
    if (showIcon && !icon) {
      icon = document.createElement('img');
      icon.id = 'splash-preview-icon';
      icon.className = 'splash-device-icon';
      icon.src = bust(`/api/apps/${id}/media/site-logo`);
      icon.alt = '';
      el.querySelector('.splash-device').append(icon);
    } else if (!showIcon) icon?.remove();
    el.querySelector('#splash-preview-title')?.classList.toggle('hidden', !el.querySelector('#splash-show-text')?.checked);
  };
  const splashSaveBtn = el.querySelector('#save-splash');
  const onSplashEdit = () => { previewSplash(); markDirty(splashSaveBtn); };
  splashInput?.addEventListener('change', onSplashEdit);
  splashSource?.addEventListener('change', onSplashEdit);
  el.querySelector('#splash-image-enabled')?.addEventListener('change', onSplashEdit);
  el.querySelector('#splash-show-icon')?.addEventListener('change', onSplashEdit);
  el.querySelector('#splash-show-text')?.addEventListener('change', onSplashEdit);
  if (tab === 'Splash') previewSplash();

  el.querySelector('#refresh-site-defaults')?.addEventListener('click', async e => {
    const btn = e.currentTarget;
    const fb = el.querySelector('#defaults-error');
    setBtnLoading(btn, true);
    try {
      const result = await post(`/apps/${id}/site-defaults`);
      const fresh = await api(`/apps/${id}`);
      a.config_json = fresh.config_json;
      a.icon_path = fresh.icon_path;
      mediaVersion = Date.now();
      state.apps = null;
      syncAppHeader(a);
      renderAppTab('Splash', a);
      if (result.warning) {
        const nextFb = el.querySelector('#defaults-error');
        nextFb.className = 'form-feedback err';
        nextFb.textContent = result.warning;
      }
    } catch (err) {
      setBtnLoading(btn, false);
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Splash');
    }
  });

  el.querySelector('#duration')?.addEventListener('input', e => {
    el.querySelector('#duration-label').textContent = `${(Number(e.target.value) / 1000).toFixed(2).replace(/0+$/, '').replace(/\.$/, '')}s`;
    markDirty(splashSaveBtn);
  });

  el.querySelector('#save-splash')?.addEventListener('click', async e => {
    const btn = e.currentTarget;
    const fb = el.querySelector('#splash-error');
    const file = splashInput?.files[0];
    const old = a.config_json?.splash || {};
    const source = splashSource?.value || 'upload';
    const image = el.querySelector('#splash-image-enabled')?.checked === true;
    setBtnLoading(btn, true);
    try {
      if (file) {
        const form = new FormData();
        form.append('image', file);
        await post(`/apps/${id}/media/splash`, form);
      } else if (image && source === 'upload' && !old.image) throw settingsError('Choose a splash image before saving.', '/splash/image');
      if (image && source === 'site-logo' && !a.config_json?.site_metadata?.icon_available) throw settingsError('Refresh website defaults or choose another image source.', '/splash/image_source');
      if (image && source === 'site-hero' && !a.config_json?.site_metadata?.hero_available) throw settingsError('Refresh website defaults or choose another image source.', '/splash/image_source');
      const splash = { ...old, type: (image || el.querySelector('#splash-show-icon').checked) ? 'slideshow' : 'static', image, image_source: source, show_site_icon: el.querySelector('#splash-show-icon').checked, show_text: el.querySelector('#splash-show-text').checked, duration: Number(el.querySelector('#duration').value) };
      await api(`/apps/${id}`, { method: 'PATCH', body: JSON.stringify({ config_json: { ...(a.config_json || {}), splash } }) });
      a.config_json = { ...(a.config_json || {}), splash };
      mediaVersion = Date.now();
      state.apps = null;
      syncAppHeader(a);
      clearDirty(btn);
      haptic(12);
      fb.className = 'form-feedback ok';
      fb.textContent = 'Saved — your splash design is ready for the next build.';
    } catch (err) {
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Splash');
    } finally {
      setBtnLoading(btn, false);
    }
  });

  // Onboarding tab logic
  const slideList = el.querySelector('#slides');
  let draggedSlide = null;
  let previewIndex = 0;
  let selectedText = null;
  let selectedControl = null;
  let movingText = null;
  let movingImage = null;
  let lastAnimatedSlide = -1;
  let lastAnimatedTransition = '';
  const slidesNow = () => slideList ? [...slideList.querySelectorAll('.slide-editor')] : [];
  const designForm = el.querySelector('.design-settings');
  const designField = name => designForm?.querySelector(`[name="${name}"]`);
  const backgroundUpload = designForm?.querySelector('[name="background_image_upload"]');
  let backgroundPreviewUrl = null;
  const designNow = () => {
    const numeric = ['button_x', 'button_y', 'button_width', 'button_text_size', 'button_radius'];
    const names = ['button_x', 'button_y', 'button_width', 'button_text_size', 'button_radius', 'button_style', 'button_color_source', 'button_color', 'button_text_color', 'button_label', 'finish_label', 'primary_color', 'secondary_color', 'background', 'background_image', 'show_skip', 'show_once', 'use_cards', 'slide_transition'];
    return Object.fromEntries(names.map(name => {
      const field = designField(name);
      return [name, field.type === 'checkbox' ? field.checked : numeric.includes(name) ? Number(field.value) : field.value];
    }));
  };
  const paintDesign = () => {
    if (!designForm) return;
    const settings = designNow();
    settings.button_x = Math.max(settings.button_width / 2, Math.min(100 - settings.button_width / 2, settings.button_x));
    const buttonColor = settings.button_color_source === 'secondary' ? settings.secondary_color : settings.button_color_source === 'custom' ? settings.button_color : settings.primary_color;
    const actions = el.querySelector('#phone-actions');
    actions.className = `phone-actions style-${settings.button_style}`;
    actions.style.left = `${settings.button_x}%`;
    actions.style.top = `${settings.button_y}%`;
    actions.style.width = `${settings.button_width}%`;
    actions.style.transform = 'translate(-50%,-50%)';
    const next = el.querySelector('#preview-next');
    next.classList.toggle('inspected', selectedControl?.kind === 'button');
    next.style.fontSize = `${settings.button_text_size}px`;
    next.style.borderRadius = `${settings.button_radius}px`;
    next.style.backgroundColor = settings.button_style === 'filled' ? buttonColor : 'transparent';
    next.style.borderColor = buttonColor;
    next.style.borderWidth = settings.button_style === 'outline' ? '1px' : '0';
    next.style.color = settings.button_style === 'filled' ? settings.button_text_color : buttonColor;
    const currentSlide = slidesNow()[previewIndex];
    const pageButtonLabel = currentSlide?.querySelector('[name=button_label]')?.value.trim();
    next.textContent = pageButtonLabel || (previewIndex === slidesNow().length - 1 ? settings.finish_label : settings.button_label);
    el.querySelector('#onboarding-phone').style.backgroundColor = settings.background;
    el.querySelector('#phone-skip').hidden = !settings.show_skip || !readBool(currentSlide, 'show_skip', true);
    el.querySelector('#phone-skip').style.color = settings.primary_color;
    designForm.querySelector('.custom-button-color').hidden = settings.button_color_source !== 'custom';
    designField('button_x').value = settings.button_x;
    el.querySelector('#button-x').value = settings.button_x;
    el.querySelector('#button-y').value = settings.button_y;
    el.querySelector('[data-range-label="button_width"]').textContent = `${settings.button_width}%`;
    el.querySelector('[data-range-label="button_text_size"]').textContent = `${settings.button_text_size}px`;
    el.querySelector('[data-range-label="button_radius"]').textContent = `${settings.button_radius}px`;
  };
  const slidesSaveBtn = el.querySelector('#save-slides');
  el.querySelector('#apply-slide-preset')?.addEventListener('click', () => {
    const card = slidesNow()[previewIndex];
    const preset = onboardingPagePresets[el.querySelector('#slide-preset')?.value];
    if (!card || !preset) return;
    Object.entries(preset).forEach(([name, value]) => {
      const field = card.querySelector(`[name="${name}"]`);
      if (!field) return;
      if (field.type === 'checkbox') field.checked = value;
      else field.value = String(value);
    });
    selectedText = null;
    selectedControl = null;
    textInspector.hidden = true;
    paintPhone();
    markDirty(slidesSaveBtn);
  });
  designForm?.addEventListener('input', () => { paintPhone(); markDirty(slidesSaveBtn); });
  designForm?.addEventListener('change', () => { paintPhone(); markDirty(slidesSaveBtn); });
  backgroundUpload?.addEventListener('change', () => {
    const file = backgroundUpload.files[0];
    if (!file) return;
    if (backgroundPreviewUrl) URL.revokeObjectURL(backgroundPreviewUrl);
    backgroundPreviewUrl = URL.createObjectURL(file);
    designField('background_image').checked = true;
    el.querySelector('#onboarding-background-label').textContent = 'Replace background image';
    el.querySelector('#remove-onboarding-background').disabled = false;
    paintPhone();
    markDirty(slidesSaveBtn);
  });
  el.querySelector('#remove-onboarding-background')?.addEventListener('click', () => {
    if (backgroundPreviewUrl) URL.revokeObjectURL(backgroundPreviewUrl);
    backgroundPreviewUrl = null;
    backgroundUpload.value = '';
    designField('background_image').checked = false;
    el.querySelector('#onboarding-background-label').textContent = 'Add a background image';
    el.querySelector('#remove-onboarding-background').disabled = true;
    paintPhone();
    markDirty(slidesSaveBtn);
  });
  el.querySelector('#button-x')?.addEventListener('input', e => { designField('button_x').value = e.target.value; paintDesign(); markDirty(slidesSaveBtn); });
  el.querySelector('#button-y')?.addEventListener('input', e => { designField('button_y').value = e.target.value; paintDesign(); markDirty(slidesSaveBtn); });

  const phone = el.querySelector('#onboarding-phone');
  const phoneSlide = el.querySelector('#phone-slide');
  const previewStage = el.querySelector('#device-preview-stage');
  const previewDevice = el.querySelector('#onboarding-device');
  const previewDevicePicker = el.querySelector('#preview-device');
  const previewPanel = el.querySelector('#preview-panel');
  const setPreviewDevice = () => {
    const model = previewDeviceModels[previewDevicePicker?.value] ? previewDevicePicker.value : 'pixel';
    const modelClass = previewDeviceModels[model];
    previewDevice.className = `device ${modelClass} device-preview-device`;
    fitPreviewDevice(previewDevice, previewStage, previewPanel.classList.contains('expanded') ? 390 : 258);
  };
  if (previewDevice && previewDevicePicker) {
    const savedModel = localStorage.getItem('alex_onboarding_device');
    if (Object.hasOwn(previewDeviceModels, savedModel)) previewDevicePicker.value = savedModel;
    setPreviewDevice();
    previewDevicePicker.addEventListener('change', () => {
      setPreviewDevice();
      localStorage.setItem('alex_onboarding_device', previewDevicePicker.value);
    });
  }
  const textInspector = el.querySelector('#text-inspector');
  const textInspectorField = name => textInspector?.querySelector(`[data-inspector-${name}]`);
  const inspectorPane = name => textInspector?.querySelector(`[data-inspector-pane="${name}"]`);
  const clamp = (value, min, max) => Math.max(min, Math.min(max, Number(value) || min));
  const readNumber = (card, name, fallback, min, max) => {
    const field = card?.querySelector(`[name="${name}"]`);
    return field && field.value !== '' ? clamp(field.value, min, max) : fallback;
  };
  const writeNumber = (card, name, value) => {
    const field = card?.querySelector(`[name="${name}"]`);
    if (field) field.value = String(value);
  };
  const readBool = (card, name, fallback = false) => card.querySelector(`[name="${name}"]`)?.checked ?? fallback;
  const readTextElements = card => {
    try {
      const value = JSON.parse(card.querySelector('[name="text_elements"]')?.value || '[]');
      if (!Array.isArray(value)) return [];
      return value.slice(0, 8).filter(item => item && typeof item === 'object').map((item, index) => ({
        id: typeof item.id === 'string' && item.id ? item.id : `custom-${index + 1}`,
        text: String(item.text || '').slice(0, 240),
        x: clamp(item.x ?? 50, 4, 96),
        y: clamp(item.y ?? 50, 4, 96),
        size: clamp(item.size ?? 20, 10, 48),
        color: /^#[0-9a-f]{6}$/i.test(item.color || '') ? item.color : '#FFFFFF',
        alignment: ['left', 'center', 'right'].includes(item.alignment) ? item.alignment : 'center',
        bold: item.bold === true,
      })).filter(item => item.text.trim());
    } catch (error) {
      console.warn('Could not read onboarding text layers:', error);
      return [];
    }
  };
  const writeTextElements = (card, items) => {
    const field = card.querySelector('[name="text_elements"]');
    if (field) field.value = JSON.stringify(items.slice(0, 8));
  };
  const updateSlideSummary = card => {
    if (!card) return;
    const title = card.querySelector('[name="title"]')?.value.trim();
    const summary = card.querySelector('[data-slide-title]');
    if (summary) summary.textContent = title || 'Untitled slide';
  };
  const inspectorRecord = () => {
    if (!selectedText) return null;
    const card = slidesNow()[previewIndex];
    if (!card) return null;
    if (selectedText.kind === 'title' || selectedText.kind === 'description') {
      const prefix = selectedText.kind;
      return {
        card, kind: prefix, textField: card.querySelector(`[name="${prefix}"]`),
        text: card.querySelector(`[name="${prefix}"]`)?.value || '',
        x: readNumber(card, `${prefix}_x`, 50, 4, 96),
        y: readNumber(card, `${prefix}_y`, prefix === 'title' ? 60 : 83, 4, 96),
        size: readNumber(card, `${prefix}_size`, prefix === 'title' ? 25 : 15, 10, 48),
        color: card.querySelector(`[name="${prefix}_color"]`)?.value || (prefix === 'title' ? '#232237' : '#77778B'),
        alignment: card.querySelector(`[name="${prefix}_alignment"]`)?.value || card.querySelector('[name="text_alignment"]')?.value || 'center',
        bold: readBool(card, `${prefix}_bold`, prefix === 'title'),
      };
    }
    const item = readTextElements(card).find(candidate => candidate.id === selectedText.id);
    return item ? { card, kind: 'custom', ...item } : null;
  };
  const paintInspector = (anchorX, anchorY) => {
    if (!textInspector) return;
    const card = slidesNow()[previewIndex];
    textInspector.querySelectorAll('[data-inspector-pane]').forEach(pane => { pane.hidden = true; });
    if (selectedControl?.kind === 'button' && card) {
      const settings = designNow();
      const pageLabel = card.querySelector('[name=button_label]').value.trim();
      textInspector.querySelector('[data-inspector-eyebrow]').textContent = 'BUTTON';
      textInspector.querySelector('[data-inspector-title]').textContent = 'Continue button';
      inspectorPane('button').hidden = false;
      textInspector.querySelector('[data-button-label]').value = pageLabel || (previewIndex === slidesNow().length - 1 ? settings.finish_label : settings.button_label);
      textInspector.querySelector('[data-button-style]').value = settings.button_style;
      textInspector.querySelector('[data-button-color]').value = settings.button_color_source === 'secondary' ? settings.secondary_color : settings.button_color_source === 'custom' ? settings.button_color : settings.primary_color;
      textInspector.querySelector('[data-button-text-color]').value = settings.button_text_color;
      textInspector.querySelector('[data-button-width]').value = settings.button_width;
      textInspector.querySelector('[data-button-width-label]').textContent = `${settings.button_width}%`;
      textInspector.querySelector('[data-button-size]').value = settings.button_text_size;
      textInspector.querySelector('[data-button-size-label]').textContent = `${settings.button_text_size}px`;
      textInspector.querySelector('[data-button-radius]').value = settings.button_radius;
      textInspector.querySelector('[data-button-radius-label]').textContent = `${settings.button_radius}px`;
      textInspector.querySelector('[data-button-x]').value = settings.button_x;
      textInspector.querySelector('[data-button-y]').value = settings.button_y;
    } else if (selectedControl?.kind === 'image' && card) {
      const fit = card.querySelector('[name=image_fit]').value;
      const positionX = readNumber(card, 'image_position_x', 50, 0, 100);
      const positionY = readNumber(card, 'image_position_y', 50, 0, 100);
      textInspector.querySelector('[data-inspector-eyebrow]').textContent = 'SLIDE ARTWORK';
      textInspector.querySelector('[data-inspector-title]').textContent = 'Image position';
      inspectorPane('image').hidden = false;
      textInspector.querySelector('[data-image-fit]').value = fit;
      textInspector.querySelector('[data-image-x]').value = positionX;
      textInspector.querySelector('[data-image-x-label]').textContent = `${positionX}%`;
      textInspector.querySelector('[data-image-y]').value = positionY;
      textInspector.querySelector('[data-image-y-label]').textContent = `${positionY}%`;
      textInspector.querySelector('[data-image-x]').disabled = fit === 'fill';
      textInspector.querySelector('[data-image-y]').disabled = fit === 'fill';
      textInspector.querySelector('[data-image-fit-help]').hidden = fit !== 'fill';
      textInspector.querySelector('[data-image-choose]').textContent = card.dataset.imageEnabled === 'true' || card.querySelector('[name=image]').files[0] ? 'Replace image' : 'Choose image';
    } else {
      const record = inspectorRecord();
      if (!record) {
        textInspector.hidden = true;
        return;
      }
      textInspector.querySelector('[data-inspector-eyebrow]').textContent = 'TEXT LAYER';
      textInspector.querySelector('[data-inspector-title]').textContent = record.kind === 'custom' ? 'Text layer' : record.kind === 'title' ? 'Heading' : 'Description';
      inspectorPane('text').hidden = false;
      textInspectorField('text').value = record.text;
      textInspectorField('size').value = record.size;
      textInspectorField('size-label').textContent = `${record.size}px`;
      textInspectorField('color').value = record.color;
      textInspectorField('align').value = record.alignment;
      textInspectorField('bold').checked = record.bold;
      textInspectorField('x').value = record.x;
      textInspectorField('y').value = record.y;
      textInspector.querySelector('[data-inspector-delete]').hidden = record.kind !== 'custom';
    }
    textInspector.hidden = false;
    const margin = 12;
    const width = Math.min(320, window.innerWidth - margin * 2);
    const height = textInspector.offsetHeight || 420;
    textInspector.style.left = `${Math.max(margin, Math.min(window.innerWidth - width - margin, anchorX ?? window.innerWidth / 2 - width / 2))}px`;
    textInspector.style.top = `${Math.max(margin, Math.min(window.innerHeight - height - margin, anchorY ?? window.innerHeight / 2 - height / 2))}px`;
  };
  const selectedAnchor = () => {
    const layer = [...(phoneSlide?.querySelectorAll('.phone-text-layer') || [])].find(item =>
      item.dataset.textKey === (selectedText?.kind === 'custom' ? 'custom' : selectedText?.kind)
      && (selectedText?.kind !== 'custom' || item.dataset.textId === selectedText.id));
    if (!layer) return null;
    const rect = layer.getBoundingClientRect();
    return { x: rect.right + 8, y: rect.top };
  };
  const openTextInspector = (kind, id, x, y) => {
    selectedText = { kind, ...(id ? { id } : {}) };
    selectedControl = null;
    const anchor = selectedAnchor();
    paintPhone();
    paintInspector(x ?? anchor?.x, y ?? anchor?.y);
  };
  const openControlInspector = (kind, x, y) => {
    selectedText = null;
    selectedControl = { kind };
    paintPhone();
    paintInspector(x, y);
  };
  const writeInspectorValue = (property, value) => {
    const record = inspectorRecord();
    if (!record) return;
    if (record.kind === 'custom') {
      const items = readTextElements(record.card);
      const item = items.find(candidate => candidate.id === selectedText.id);
      if (!item) return;
      item[property] = value;
      writeTextElements(record.card, items);
    } else {
      const prefix = record.kind;
      if (property === 'text') record.textField.value = String(value).slice(0, 240);
      else if (property === 'x' || property === 'y') writeNumber(record.card, `${prefix}_${property}`, value);
      else if (property === 'size') writeNumber(record.card, `${prefix}_size`, value);
      else if (property === 'color') record.card.querySelector(`[name="${prefix}_color"]`).value = value;
      else if (property === 'alignment') record.card.querySelector(`[name="${prefix}_alignment"]`).value = value;
      else if (property === 'bold') record.card.querySelector(`[name="${prefix}_bold"]`).checked = value;
    }
    updateSlideSummary(record.card);
    markDirty(slidesSaveBtn);
    paintPhone();
    if (property === 'size') textInspectorField('size-label').textContent = `${value}px`;
  };
  const buttonActions = el.querySelector('#phone-actions');
  let movingButton = false, movedButton = false, buttonPointerStarted = false;
  buttonActions?.addEventListener('pointerdown', event => {
    if (!event.target.closest('#preview-next')) return;
    movingButton = true; movedButton = false; buttonPointerStarted = true;
    buttonActions.setPointerCapture(event.pointerId);
    event.preventDefault();
  });
  buttonActions?.addEventListener('pointermove', event => {
    if (!movingButton) return;
    movedButton = true;
    const rect = phone.getBoundingClientRect();
    designField('button_x').value = Math.round(Math.max(4, Math.min(96, (event.clientX - rect.left) / rect.width * 100)));
    designField('button_y').value = Math.round(Math.max(8, Math.min(94, (event.clientY - rect.top) / rect.height * 100)));
    paintDesign();
  });
  buttonActions?.addEventListener('pointerup', () => { movingButton = false; if (movedButton) markDirty(slidesSaveBtn); });
  buttonActions?.addEventListener('pointercancel', () => { movingButton = false; buttonPointerStarted = false; if (movedButton) markDirty(slidesSaveBtn); });
  buttonActions?.addEventListener('click', event => {
    const buttonClick = buttonPointerStarted || event.target.closest('#preview-next');
    buttonPointerStarted = false;
    if (movedButton) { event.preventDefault(); event.stopPropagation(); movedButton = false; return; }
    if (buttonClick) {
      event.preventDefault();
      event.stopPropagation();
      openControlInspector('button', event.clientX + 10, event.clientY + 10);
    }
  }, true);

  const paintPhone = () => {
    if (!slideList) return;
    const cards = slidesNow();
    if (!cards.length) {
      phoneSlide.innerHTML = '<div class="phone-empty">Add a slide to preview your design.</div>';
      el.querySelector('#phone-dots').innerHTML = '';
      el.querySelector('#preview-step').textContent = '00 / 00';
      paintDesign();
      return;
    }
    previewIndex = Math.max(0, Math.min(previewIndex, cards.length - 1));
    const card = cards[previewIndex];
    const title = card.querySelector('[name=title]').value;
    const description = card.querySelector('[name=description]').value;
    const layout = card.querySelector('[name=layout]').value;
    const file = card.querySelector('[name=image]').files[0];
    const hasImage = !!file || card.dataset.imageEnabled === 'true';
    const source = file ? card.dataset.previewUrl : (hasImage ? bust(`/api/apps/${id}/media/slide-${card.dataset.sourceIndex}`) : '');
    const imageFit = card.querySelector('[name=image_fit]').value;
    const backgroundUploadFile = backgroundUpload?.files[0];
    const backgroundImageSource = backgroundUploadFile
      ? backgroundPreviewUrl
      : (designField('background_image')?.checked ? bust(`/api/apps/${id}/media/onboarding-background`) : '');
    const canvas = el.querySelector('.phone-canvas');
    canvas.style.backgroundColor = designForm ? designField('background').value : '#FAF9FF';
    canvas.style.backgroundImage = backgroundImageSource ? `url("${backgroundImageSource}")` : 'none';
    canvas.style.backgroundSize = 'cover';
    canvas.style.backgroundPosition = 'center';
    const imagePositionX = readNumber(card, 'image_position_x', 50, 0, 100);
    const imagePositionY = readNumber(card, 'image_position_y', 50, 0, 100);
    const cardColor = card.querySelector('[name=card_color]').value;
    const cardRadius = Number(card.querySelector('[name=card_radius]').value);
    const cardShadow = card.querySelector('[name=card_shadow]').checked;
    const useCards = designForm ? designField('use_cards').checked : true;
    const hasCard = useCards && !['image', 'overlay'].includes(layout);
    const cardWidth = hasCard ? readNumber(card, 'card_width', 88, 40, 100) : 100;
    const cardHeight = hasCard ? readNumber(card, 'card_height', 78, 40, 100) : 100;
    const transition = designForm ? designField('slide_transition').value : 'cards';
    phoneSlide.style.width = `${cardWidth}%`;
    phoneSlide.style.height = `${cardHeight}%`;
    phoneSlide.style.backgroundColor = hasCard ? cardColor : 'transparent';
    phoneSlide.style.borderRadius = hasCard ? `${cardRadius}px` : '0px';
    phoneSlide.style.boxShadow = hasCard && cardShadow ? '0 8px 20px #25204a20' : 'none';
    phone.classList.toggle('no-cards', !hasCard);
    const textLayer = (kind, text, fallback, size, color, x, y, alignment, bold) => {
      const value = text || fallback;
      const active = selectedText?.kind === kind;
      return `<div class="phone-text-layer ${active ? 'selected' : ''}" role="button" tabindex="0" aria-label="Edit ${kind === 'title' ? 'heading' : kind === 'description' ? 'description' : 'text layer'}" data-text-key="${kind}" style="left:${clamp(x, 4, 96)}%;top:${clamp(y, 4, 96)}%;font-size:${clamp(size, 10, 48)}px;color:${esc(color)};text-align:${alignment};font-weight:${bold ? 750 : 450}">${esc(value)}</div>`;
    };
    const extras = readTextElements(card);
    const textMarkup = layout !== 'image'
      ? textLayer('title', title, 'Tap to add a heading', readNumber(card, 'title_size', 25, 10, 48), card.querySelector('[name=title_color]').value, readNumber(card, 'title_x', 50, 4, 96), readNumber(card, 'title_y', layout === 'text' ? 38 : 60, 4, 96), card.querySelector('[name=title_alignment]').value, readBool(card, 'title_bold', true))
        + textLayer('description', description, 'Tap to add a description', readNumber(card, 'description_size', 15, 10, 48), card.querySelector('[name=description_color]').value, readNumber(card, 'description_x', 50, 4, 96), readNumber(card, 'description_y', layout === 'text' ? 65 : 83, 4, 96), card.querySelector('[name=description_alignment]').value, readBool(card, 'description_bold'))
      : '';
    const extraMarkup = extras.map(item => `<div class="phone-text-layer custom ${selectedText?.kind === 'custom' && selectedText.id === item.id ? 'selected' : ''}" role="button" tabindex="0" aria-label="Edit added text" data-text-key="custom" data-text-id="${esc(item.id)}" style="left:${item.x}%;top:${item.y}%;font-size:${item.size}px;color:${esc(item.color)};text-align:${item.alignment};font-weight:${item.bold ? 750 : 450}">${esc(item.text)}</div>`).join('');
    const imageClass = layout === 'image' ? 'image-only' : layout === 'overlay' ? 'overlay' : 'mixed';
    const imageMarkup = hasImage && layout !== 'text' ? `<img class="phone-slide-image ${imageClass} fit-${imageFit} ${imageFit === 'fill' ? '' : 'can-move'} ${selectedControl?.kind === 'image' ? 'selected' : ''}" src="${esc(source)}" alt="" role="button" tabindex="0" aria-label="Edit slide image position" draggable="false" style="object-position:${imagePositionX}% ${imagePositionY}%">` : '';
    phoneSlide.innerHTML = `${imageMarkup}${textMarkup}${extraMarkup}`;
    phoneSlide.classList.toggle('layout-overlay', layout === 'overlay');
    const titleLayer = phoneSlide.querySelector('[data-text-key="title"]');
    const descriptionLayer = phoneSlide.querySelector('[data-text-key="description"]');
    let textLayoutAdjusted = false;
    if (titleLayer && descriptionLayer) {
      const bounds = phoneSlide.getBoundingClientRect();
      const readLayerBounds = () => ({
        title: titleLayer.getBoundingClientRect(),
        description: descriptionLayer.getBoundingClientRect(),
      });
      const moveLayer = (layer, kind, deltaPx) => {
        const currentY = Number.parseFloat(layer.style.top);
        const nextY = clamp(currentY + deltaPx / bounds.height * 100, 4, 96);
        const movedPx = (nextY - currentY) / 100 * bounds.height;
        if (Math.abs(movedPx) < 0.5) return 0;
        layer.style.top = `${nextY}%`;
        writeNumber(card, `${kind}_y`, Math.round(nextY));
        textLayoutAdjusted = true;
        return movedPx;
      };
      let rects = readLayerBounds();
      let overlap = rects.title.bottom + 8 - rects.description.top;
      if (overlap > 0) {
        const roomBelow = Math.max(0, bounds.bottom - 8 - rects.description.bottom);
        moveLayer(descriptionLayer, 'description', Math.min(overlap, roomBelow));
        rects = readLayerBounds();
        overlap = rects.title.bottom + 8 - rects.description.top;
        if (overlap > 0) {
          const roomAbove = Math.max(0, rects.title.top - bounds.top - 8);
          moveLayer(titleLayer, 'title', -Math.min(overlap, roomAbove));
        }
        for (const [layer, kind] of [[descriptionLayer, 'description'], [titleLayer, 'title']]) {
          rects = readLayerBounds();
          while (rects.title.bottom + 8 > rects.description.top && Number.parseFloat(layer.style.fontSize) > 10) {
            const size = Number.parseFloat(layer.style.fontSize) - 1;
            layer.style.fontSize = `${size}px`;
            writeNumber(card, `${kind}_size`, size);
            textLayoutAdjusted = true;
            rects = readLayerBounds();
          }
        }
      }
    }
    if (textLayoutAdjusted) markDirty(slidesSaveBtn);
    const transitionClass = `transition-${transition}`;
    if (previewIndex !== lastAnimatedSlide || transition !== lastAnimatedTransition) {
      phoneSlide.classList.remove('transition-fade', 'transition-slide', 'transition-zoom', 'transition-flip', 'transition-cards', 'transition-rotate', 'transition-rise');
      void phoneSlide.offsetWidth;
      phoneSlide.classList.add(transitionClass);
      lastAnimatedSlide = previewIndex;
      lastAnimatedTransition = transition;
    }
    el.querySelector('#phone-dots').innerHTML = cards.map((_, i) => `<i class="${i === previewIndex ? 'active' : ''}"></i>`).join('');
    el.querySelector('#preview-step').textContent = `${String(previewIndex + 1).padStart(2, '0')} / ${String(cards.length).padStart(2, '0')}`;
    el.querySelector('#preview-caption').textContent = title || `Slide ${previewIndex + 1}`;
    el.querySelector('#slide-count').textContent = `${cards.length} / 5`;
    cards.forEach((slide, index) => {
      slide.classList.toggle('active', index === previewIndex);
      slide.querySelector('[data-select-slide]').setAttribute('aria-current', index === previewIndex ? 'true' : 'false');
      updateSlideSummary(slide);
    });
    paintDesign();
    if (selectedText && !inspectorRecord()) {
      selectedText = null;
      textInspector.hidden = true;
    } else if (selectedText && !textInspector.hidden && !textInspector.contains(document.activeElement)) {
      const anchor = selectedAnchor();
      paintInspector(anchor?.x, anchor?.y);
    } else if (selectedControl && !textInspector.hidden && !textInspector.contains(document.activeElement)) {
      paintInspector();
    }
  };

  const renumberSlides = () => {
    slidesNow().forEach((card, index) => {
      card.querySelector('.slide-number').textContent = `SLIDE ${String(index + 1).padStart(2, '0')}`;
      card.querySelector('[data-move=up]').disabled = index === 0;
      card.querySelector('[data-move=down]').disabled = index === slidesNow().length - 1;
      card.querySelector('[data-select-slide]').setAttribute('aria-current', index === previewIndex ? 'true' : 'false');
    });
    const addSlide = el.querySelector('#add-slide');
    if (addSlide) addSlide.disabled = slidesNow().length >= 5;
    paintPhone();
  };

  const refreshSlideImagePicker = card => {
    const background = card.querySelector('[name=layout]').value === 'overlay';
    const hasImage = card.dataset.imageEnabled === 'true' || !!card.querySelector('[name=image]').files[0];
    card.querySelector('[data-image-picker-title]').textContent = hasImage
      ? (background ? 'Replace background image' : 'Replace slide image')
      : (background ? 'Add a background image' : 'Add a slide image');
    card.querySelector('[data-image-picker-help]').textContent = background
      ? 'Full-screen backdrop · PNG, JPG or WebP'
      : 'Optional · PNG, JPG or WebP';
  };

  slideList?.addEventListener('input', event => {
    if (event.target.name === 'card_radius') event.target.closest('.field').querySelector('[data-radius-label]').textContent = `${event.target.value}px`;
    if (event.target.name === 'card_width') event.target.closest('.field').querySelector('[data-card-width-label]').textContent = `${event.target.value}%`;
    if (event.target.name === 'card_height') event.target.closest('.field').querySelector('[data-card-height-label]').textContent = `${event.target.value}%`;
    if (event.target.name === 'image_position_x') event.target.closest('.field').querySelector('[data-image-x-label]').textContent = `${event.target.value}%`;
    if (event.target.name === 'image_position_y') event.target.closest('.field').querySelector('[data-image-y-label]').textContent = `${event.target.value}%`;
    if (event.target.name === 'title') updateSlideSummary(event.target.closest('.slide-editor'));
    paintPhone();
    markDirty(slidesSaveBtn);
  });
  slideList?.addEventListener('change', event => {
    if (event.target.matches('[name=image]') && event.target.files[0]) {
      const card = event.target.closest('.slide-editor');
      if (card.dataset.previewUrl) URL.revokeObjectURL(card.dataset.previewUrl);
      card.dataset.previewUrl = URL.createObjectURL(event.target.files[0]);
      card.dataset.imageEnabled = 'true';
      card.querySelector('[name=layout]').value = card.querySelector('[name=layout]').value === 'text' ? 'mixed' : card.querySelector('[name=layout]').value;
      refreshSlideImagePicker(card);
    }
    if (event.target.matches('[name=layout]')) refreshSlideImagePicker(event.target.closest('.slide-editor'));
    if (event.target.matches('[name=image_fit]')) {
      const card = event.target.closest('.slide-editor');
      const disabled = event.target.value === 'fill';
      card.querySelectorAll('.image-position-control input').forEach(input => { input.disabled = disabled; });
      card.querySelector('.image-position-help').textContent = disabled
        ? 'Positioning is unavailable when the image is stretched to fill.'
        : 'Drag the image in the preview or adjust its horizontal and vertical focus.';
    }
    paintPhone();
    markDirty(slidesSaveBtn);
  });
  slideList?.addEventListener('click', async event => {
    const card = event.target.closest('.slide-editor');
    if (!card) return;
    if (event.target.closest('[data-select-slide]')) {
      previewIndex = slidesNow().indexOf(card);
      selectedText = null;
      selectedControl = null;
      textInspector.hidden = true;
      paintPhone();
      return;
    } else if (event.target.closest('[data-remove]')) {
      const ok = await confirmDialog({
        title: 'Remove this slide?',
        message: 'This slide and its copy will be removed from your onboarding flow.',
        confirmLabel: 'Remove slide',
        danger: true,
      });
      if (!ok) return;
      card.remove();
      previewIndex = Math.min(previewIndex, slidesNow().length - 1);
      selectedText = null;
      selectedControl = null;
      textInspector.hidden = true;
      markDirty(slidesSaveBtn);
    } else if (event.target.closest('[data-move=up]') && card.previousElementSibling) {
      slideList.insertBefore(card, card.previousElementSibling);
      markDirty(slidesSaveBtn);
    } else if (event.target.closest('[data-move=down]') && card.nextElementSibling) {
      slideList.insertBefore(card.nextElementSibling, card);
      markDirty(slidesSaveBtn);
    }
    renumberSlides();
  });
  slideList?.addEventListener('dragstart', event => {
    draggedSlide = event.target.closest('.slide-editor');
    if (draggedSlide) { draggedSlide.classList.add('dragging'); event.dataTransfer.effectAllowed = 'move'; }
  });
  slideList?.addEventListener('dragend', () => { draggedSlide?.classList.remove('dragging'); draggedSlide = null; renumberSlides(); });
  slideList?.addEventListener('dragover', event => {
    event.preventDefault();
    const target = event.target.closest('.slide-editor');
    if (target && draggedSlide && target !== draggedSlide) {
      const rect = target.getBoundingClientRect();
      slideList.insertBefore(draggedSlide, event.clientY > rect.top + rect.height / 2 ? target.nextSibling : target);
    }
  });
  el.querySelector('#add-slide')?.addEventListener('click', () => {
    if (slidesNow().length >= 5) return;
    slideList.insertAdjacentHTML('beforeend', slideMarkup({}, slidesNow().length));
    previewIndex = slidesNow().length - 1;
    selectedText = null;
    selectedControl = null;
    textInspector.hidden = true;
    markDirty(slidesSaveBtn);
    renumberSlides();
  });
  el.querySelector('#add-preview-text')?.addEventListener('click', () => {
    const card = slidesNow()[previewIndex];
    if (!card) return;
    const items = readTextElements(card);
    if (items.length >= 8) {
      const fb = el.querySelector('#slides-error');
      fb.className = 'form-feedback err';
      fb.textContent = 'A slide can have up to eight added text layers.';
      return;
    }
    const id = `text-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
    const hasArtwork = card.querySelector('[name="layout"]').value !== 'text';
    items.push({ id, text: 'Your text', x: 50, y: hasArtwork ? 30 : 88, size: 20, color: hasArtwork ? '#FFFFFF' : '#5B4DFF', alignment: 'center', bold: true });
    writeTextElements(card, items);
    selectedText = { kind: 'custom', id };
    selectedControl = null;
    paintPhone();
    paintInspector(window.innerWidth / 2 - 135, window.innerHeight / 2 - 170);
    markDirty(slidesSaveBtn);
  });
  const closeInspector = () => { selectedText = null; selectedControl = null; textInspector.hidden = true; paintPhone(); };
  textInspector?.querySelector('[data-inspector-close]')?.addEventListener('click', closeInspector);
  el.addEventListener('pointerdown', event => {
    if ((!selectedText && !selectedControl) || textInspector?.hidden || textInspector.contains(event.target)) return;
    if (event.target.closest('.phone-text-layer, .phone-slide-image, #preview-next')) return;
    closeInspector();
  }, true);
  textInspector?.querySelector('[data-inspector-delete]')?.addEventListener('click', () => {
    const record = inspectorRecord();
    if (!record || record.kind !== 'custom') return;
    writeTextElements(record.card, readTextElements(record.card).filter(item => item.id !== selectedText.id));
    selectedText = null;
    textInspector.hidden = true;
    paintPhone();
    markDirty(slidesSaveBtn);
  });
  const updateButtonInspector = target => {
    const card = slidesNow()[previewIndex];
    if (!card) return;
    if (target.matches('[data-button-label]')) card.querySelector('[name=button_label]').value = target.value.slice(0, 32);
    else {
      const fields = {
        '[data-button-style]': 'button_style',
        '[data-button-text-color]': 'button_text_color',
        '[data-button-width]': 'button_width',
        '[data-button-size]': 'button_text_size',
        '[data-button-radius]': 'button_radius',
        '[data-button-x]': 'button_x',
        '[data-button-y]': 'button_y',
      };
      const name = Object.keys(fields).find(selector => target.matches(selector));
      if (target.matches('[data-button-color]')) {
        designField('button_color_source').value = 'custom';
        designField('button_color').value = target.value;
      } else if (name) designField(fields[name]).value = target.value;
    }
    textInspector.querySelector('[data-button-width-label]').textContent = `${textInspector.querySelector('[data-button-width]').value}%`;
    textInspector.querySelector('[data-button-size-label]').textContent = `${textInspector.querySelector('[data-button-size]').value}px`;
    textInspector.querySelector('[data-button-radius-label]').textContent = `${textInspector.querySelector('[data-button-radius]').value}px`;
    paintPhone();
    markDirty(slidesSaveBtn);
  };
  const updateImageInspector = target => {
    const card = slidesNow()[previewIndex];
    if (!card) return;
    if (target.matches('[data-image-fit]')) card.querySelector('[name=image_fit]').value = target.value;
    else if (target.matches('[data-image-x]')) writeNumber(card, 'image_position_x', target.value);
    else if (target.matches('[data-image-y]')) writeNumber(card, 'image_position_y', target.value);
    textInspector.querySelector('[data-image-x-label]').textContent = `${textInspector.querySelector('[data-image-x]').value}%`;
    textInspector.querySelector('[data-image-y-label]').textContent = `${textInspector.querySelector('[data-image-y]').value}%`;
    paintPhone();
    if (target.matches('[data-image-fit]')) paintInspector();
    markDirty(slidesSaveBtn);
  };
  textInspector?.addEventListener('input', event => {
    if (event.target.matches('[data-inspector-text]')) writeInspectorValue('text', event.target.value);
    else if (event.target.matches('[data-inspector-size]')) writeInspectorValue('size', Number(event.target.value));
    else if (event.target.matches('[data-inspector-x]')) writeInspectorValue('x', Number(event.target.value));
    else if (event.target.matches('[data-inspector-y]')) writeInspectorValue('y', Number(event.target.value));
    else if (event.target.matches('[data-button-label], [data-button-color], [data-button-text-color], [data-button-width], [data-button-size], [data-button-radius], [data-button-x], [data-button-y]')) updateButtonInspector(event.target);
    else if (event.target.matches('[data-image-x], [data-image-y]')) updateImageInspector(event.target);
  });
  textInspector?.addEventListener('change', event => {
    if (event.target.matches('[data-inspector-color]')) writeInspectorValue('color', event.target.value);
    else if (event.target.matches('[data-inspector-align]')) writeInspectorValue('alignment', event.target.value);
    else if (event.target.matches('[data-inspector-bold]')) writeInspectorValue('bold', event.target.checked);
    else if (event.target.matches('[data-button-style], [data-button-color], [data-button-text-color], [data-button-width], [data-button-size], [data-button-radius], [data-button-x], [data-button-y]')) updateButtonInspector(event.target);
    else if (event.target.matches('[data-image-fit], [data-image-x], [data-image-y]')) updateImageInspector(event.target);
  });
  textInspector?.querySelector('[data-image-choose]')?.addEventListener('click', () => slidesNow()[previewIndex]?.querySelector('[name=image]').click());
  phoneSlide?.addEventListener('pointerdown', event => {
    const image = event.target.closest('.phone-slide-image');
    if (image) {
      const card = slidesNow()[previewIndex];
      const imageFrame = image.getBoundingClientRect();
      const naturalWidth = image.naturalWidth || imageFrame.width;
      const naturalHeight = image.naturalHeight || imageFrame.height;
      const fit = card.querySelector('[name=image_fit]').value;
      const scale = fit === 'contain'
        ? Math.min(imageFrame.width / naturalWidth, imageFrame.height / naturalHeight)
        : Math.max(imageFrame.width / naturalWidth, imageFrame.height / naturalHeight);
      movingImage = {
        card,
        image,
        x: event.clientX,
        y: event.clientY,
        startX: readNumber(card, 'image_position_x', 50, 0, 100),
        startY: readNumber(card, 'image_position_y', 50, 0, 100),
        renderedWidth: fit === 'fill' ? imageFrame.width : naturalWidth * scale,
        renderedHeight: fit === 'fill' ? imageFrame.height : naturalHeight * scale,
        frameWidth: imageFrame.width,
        frameHeight: imageFrame.height,
        moved: false,
        canMove: fit !== 'fill',
      };
      phoneSlide.setPointerCapture(event.pointerId);
      event.preventDefault();
      return;
    }
    const layer = event.target.closest('.phone-text-layer');
    if (!layer) return;
    const bounds = layer.getBoundingClientRect();
    movingText = {
      layer,
      x: event.clientX,
      y: event.clientY,
      offsetX: event.clientX - (bounds.left + bounds.width / 2),
      offsetY: event.clientY - (bounds.top + bounds.height / 2),
      moved: false,
    };
    phoneSlide.setPointerCapture(event.pointerId);
    event.preventDefault();
  });
  phoneSlide?.addEventListener('pointermove', event => {
    if (!movingImage?.canMove) return;
    const deltaX = event.clientX - movingImage.x;
    const deltaY = event.clientY - movingImage.y;
    if (Math.abs(deltaX) + Math.abs(deltaY) > 3) movingImage.moved = true;
    if (!movingImage.moved) return;
    const horizontalSpace = movingImage.frameWidth - movingImage.renderedWidth;
    const verticalSpace = movingImage.frameHeight - movingImage.renderedHeight;
    const positionX = horizontalSpace ? clamp(movingImage.startX + deltaX / horizontalSpace * 100, 0, 100) : movingImage.startX;
    const positionY = verticalSpace ? clamp(movingImage.startY + deltaY / verticalSpace * 100, 0, 100) : movingImage.startY;
    movingImage.image.style.objectPosition = `${positionX}% ${positionY}%`;
    writeNumber(movingImage.card, 'image_position_x', Math.round(positionX));
    writeNumber(movingImage.card, 'image_position_y', Math.round(positionY));
    movingImage.card.querySelector('[data-image-x-label]').textContent = `${Math.round(positionX)}%`;
    movingImage.card.querySelector('[data-image-y-label]').textContent = `${Math.round(positionY)}%`;
  });
  const finishImageDrag = event => {
    if (!movingImage) return;
    const { moved } = movingImage;
    movingImage = null;
    if (moved) {
      selectedText = null;
      selectedControl = { kind: 'image' };
      paintPhone();
      paintInspector(event.clientX + 10, event.clientY + 10);
      markDirty(slidesSaveBtn);
    } else openControlInspector('image', event.clientX + 10, event.clientY + 10);
  };
  phoneSlide?.addEventListener('pointerup', finishImageDrag);
  phoneSlide?.addEventListener('pointercancel', () => { movingImage = null; });
  phoneSlide?.addEventListener('pointermove', event => {
    if (!movingText) return;
    const dx = event.clientX - movingText.x, dy = event.clientY - movingText.y;
    if (Math.abs(dx) + Math.abs(dy) > 3) movingText.moved = true;
    if (!movingText.moved) return;
    const rect = phoneSlide.getBoundingClientRect();
    const centerX = event.clientX - movingText.offsetX;
    const centerY = event.clientY - movingText.offsetY;
    const x = clamp((centerX - rect.left) / rect.width * 100, 4, 96);
    const y = clamp((centerY - rect.top) / rect.height * 100, 4, 96);
    movingText.layer.style.left = `${x}%`;
    movingText.layer.style.top = `${y}%`;
    const kind = movingText.layer.dataset.textKey;
    const id = movingText.layer.dataset.textId;
    const card = slidesNow()[previewIndex];
    if (kind === 'custom') {
      const items = readTextElements(card);
      const item = items.find(candidate => candidate.id === id);
      if (item) { item.x = Math.round(x); item.y = Math.round(y); writeTextElements(card, items); }
    } else {
      writeNumber(card, `${kind}_x`, Math.round(x));
      writeNumber(card, `${kind}_y`, Math.round(y));
    }
  });
  const finishTextDrag = event => {
    if (!movingText) return;
    const { layer, moved } = movingText;
    movingText = null;
    if (moved) {
      selectedText = { kind: layer.dataset.textKey, ...(layer.dataset.textId ? { id: layer.dataset.textId } : {}) };
      paintPhone();
      markDirty(slidesSaveBtn);
    } else {
      openTextInspector(layer.dataset.textKey, layer.dataset.textId, event.clientX + 10, event.clientY + 10);
    }
  };
  phoneSlide?.addEventListener('pointerup', finishTextDrag);
  phoneSlide?.addEventListener('pointercancel', () => { movingText = null; });
  phoneSlide?.addEventListener('keydown', event => {
    const image = event.target.closest('.phone-slide-image');
    if (image && (event.key === 'Enter' || event.key === ' ')) {
      event.preventDefault();
      openControlInspector('image');
      return;
    }
    const layer = event.target.closest('.phone-text-layer');
    if (layer && (event.key === 'Enter' || event.key === ' ')) {
      event.preventDefault();
      openTextInspector(layer.dataset.textKey, layer.dataset.textId, event.clientX || undefined, event.clientY || undefined);
    }
  });
  el.querySelector('#expand-preview')?.addEventListener('click', event => {
    const panel = el.querySelector('#preview-panel');
    const expanded = panel.classList.toggle('expanded');
    setPreviewDevice();
    event.currentTarget.setAttribute('aria-expanded', String(expanded));
    event.currentTarget.textContent = expanded ? '× Close preview' : '⛶ Full screen';
  });
  el.addEventListener('keydown', event => {
    if (event.key === 'Escape') {
      const panel = el.querySelector('#preview-panel');
      if (panel?.classList.contains('expanded')) {
        panel.classList.remove('expanded');
        setPreviewDevice();
        const expand = el.querySelector('#expand-preview');
        expand.setAttribute('aria-expanded', 'false');
        expand.textContent = '⛶ Full screen';
      }
    }
  }, { once: true });
  el.querySelector('#preview-prev')?.addEventListener('click', () => { previewIndex = (previewIndex + slidesNow().length - 1) % Math.max(slidesNow().length, 1); paintPhone(); });
  const nextPreview = () => { previewIndex = (previewIndex + 1) % Math.max(slidesNow().length, 1); paintPhone(); };
  el.querySelector('#preview-forward')?.addEventListener('click', nextPreview);
  el.querySelector('#preview-next')?.addEventListener('click', nextPreview);

  el.querySelector('#save-slides')?.addEventListener('click', async e => {
    const btn = e.currentTarget;
    const fb = el.querySelector('#slides-error');
    const cards = slidesNow();
    setBtnLoading(btn, true);
    try {
      const missingImageIndex = cards.findIndex(card =>
      ['image', 'overlay'].includes(card.querySelector('[name=layout]').value)
        && card.dataset.imageEnabled !== 'true'
        && !card.querySelector('[name=image]').files[0]);
      if (missingImageIndex >= 0) {
        throw settingsError(
        'Add an image to every image-only or image-overlay slide before saving.',
          `/onboarding/${missingImageIndex}/image`,
        );
      }
      const preservedImages = new Map();
      for (let index = 0; index < cards.length; index++) {
        const card = cards[index];
        const hasImage = (card.dataset.imageEnabled === 'true' || !!card.querySelector('[name=image]').files[0]) && card.querySelector('[name=layout]').value !== 'text';
        const sourceIndex = Number(card.dataset.sourceIndex);
        if (hasImage && !card.querySelector('[name=image]').files[0] && sourceIndex !== index) {
          const response = await fetch(`/api/apps/${id}/media/slide-${sourceIndex}`, { credentials: 'same-origin' });
          if (!response.ok) throw new Error('Could not preserve a slide image while reordering.');
          preservedImages.set(index, await response.blob());
        }
      }
      const backgroundFile = backgroundUpload?.files[0];
      if (backgroundFile) {
        const form = new FormData();
        form.append('image', backgroundFile, 'onboarding-background.png');
        await post(`/apps/${id}/media/onboarding-background`, form);
      }
      const onboarding = [];
      for (let index = 0; index < cards.length; index++) {
        const card = cards[index];
        const file = card.querySelector('[name=image]').files[0];
        const layout = card.querySelector('[name=layout]').value;
        const imagePositionX = readNumber(card, 'image_position_x', 50, 0, 100);
        const imagePositionY = readNumber(card, 'image_position_y', 50, 0, 100);
        const hasImage = (card.dataset.imageEnabled === 'true' || !!file) && layout !== 'text';
        const image = hasImage ? (file || preservedImages.get(index)) : null;
        if (image) {
          const form = new FormData();
          form.append('image', image, `slide-${index}.png`);
          await post(`/apps/${id}/media/slide-${index}`, form);
        }
        onboarding.push({
          title: card.querySelector('[name=title]').value,
          description: card.querySelector('[name=description]').value,
          layout,
          image: hasImage,
          image_fit: card.querySelector('[name=image_fit]').value,
          image_position: imagePositionY <= 20 ? 'top' : imagePositionY >= 80 ? 'bottom' : 'center',
          image_position_x: imagePositionX,
          image_position_y: imagePositionY,
          text_alignment: card.querySelector('[name=text_alignment]').value,
          card_color: card.querySelector('[name=card_color]').value,
          card_radius: Number(card.querySelector('[name=card_radius]').value),
          card_shadow: card.querySelector('[name=card_shadow]').checked,
          card_width: readNumber(card, 'card_width', 88, 40, 100),
          card_height: readNumber(card, 'card_height', 78, 40, 100),
          title_size: readNumber(card, 'title_size', 25, 10, 48),
          title_color: card.querySelector('[name=title_color]').value,
          title_x: readNumber(card, 'title_x', 50, 4, 96),
          title_y: readNumber(card, 'title_y', layout === 'text' ? 38 : 60, 4, 96),
          title_alignment: card.querySelector('[name=title_alignment]').value,
          title_bold: readBool(card, 'title_bold', true),
          description_size: readNumber(card, 'description_size', 15, 10, 48),
          description_color: card.querySelector('[name=description_color]').value,
          description_x: readNumber(card, 'description_x', 50, 4, 96),
          description_y: readNumber(card, 'description_y', layout === 'text' ? 65 : 83, 4, 96),
          description_alignment: card.querySelector('[name=description_alignment]').value,
          description_bold: readBool(card, 'description_bold'),
          show_skip: readBool(card, 'show_skip', true),
          button_label: card.querySelector('[name=button_label]').value.trim(),
          text_elements: readTextElements(card),
        });
      }
      const onboardingSettings = designForm ? designNow() : (a.config_json?.onboarding_settings || {});
      await api(`/apps/${id}`, { method: 'PATCH', body: JSON.stringify({ config_json: { ...(a.config_json || {}), onboarding, onboarding_settings: onboardingSettings } }) });
      a.config_json = { ...(a.config_json || {}), onboarding, onboarding_settings: onboardingSettings };
      mediaVersion = Date.now();
      state.apps = null;
      syncAppHeader(a);
      cards.forEach((card, index) => { card.dataset.sourceIndex = String(index); card.dataset.imageEnabled = String(onboarding[index].image); });
      renumberSlides();
      clearDirty(btn);
      haptic(12);
      fb.className = 'form-feedback ok';
      fb.textContent = 'Saved — your onboarding design is ready for the next build.';
    } catch (err) {
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Onboarding');
    } finally {
      setBtnLoading(btn, false);
    }
  });
  if (tab === 'Onboarding') renumberSlides();

  // Notifications & Offline tabs
  const integrationsForm = el.querySelector('#integrations-form');
  const integrationsSaveButton = el.querySelector('#save-integrations');
  integrationsForm?.addEventListener('input', () => markDirty(integrationsSaveButton));
  integrationsForm?.addEventListener('change', () => markDirty(integrationsSaveButton));
  integrationsForm?.addEventListener('submit', async event => {
    event.preventDefault();
    const form = new FormData(integrationsForm);
    const feedback = el.querySelector('#integrations-feedback');
    const parseHeaders = fieldName => {
      let headers;
      try {
        headers = JSON.parse(String(form.get(fieldName) || '{}'));
      } catch {
        throw new Error(`${fieldName.replace('_', ' ')} must be a valid JSON object.`);
      }
      if (!headers || typeof headers !== 'object' || Array.isArray(headers)) {
        throw new Error(`${fieldName.replace('_', ' ')} must be a JSON object.`);
      }
      for (const [name, value] of Object.entries(headers)) {
        if (!/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(name) || /^(host|content-length|connection|transfer-encoding|x-alex-onboarding-event)$/i.test(name)) {
          throw new Error(`"${name}" is not an allowed HTTP header name.`);
        }
        if (typeof value !== 'string' || /[\r\n]/.test(value)) {
          throw new Error(`Header "${name}" must have a single-line text value.`);
        }
      }
      if (JSON.stringify(headers).length > 2048) throw new Error('Headers must be under 2 KB.');
      return headers;
    };
    const readApi = (prefix, enabled) => {
      const endpoint = String(form.get(`${prefix}_endpoint`) || '').trim();
      const method = String(form.get(`${prefix}_method`) || 'POST');
      const body = String(form.get(`${prefix}_body`) || '').trim();
      if (enabled) {
        if (!endpoint || endpoint.length > 2048) throw new Error('Enabled API requests need an endpoint under 2 KB.');
        let parsed;
        try { parsed = new URL(endpoint); } catch { throw new Error('Enter a valid HTTPS API endpoint.'); }
        if (parsed.protocol !== 'https:' || parsed.username || parsed.password) {
          throw new Error('API endpoints must use HTTPS and cannot contain credentials.');
        }
      }
      if (body.length > 4096) throw new Error('Request bodies must be under 4 KB.');
      if (body) {
        try { JSON.parse(body); } catch { throw new Error('Request bodies must be valid JSON.'); }
      }
      if (method === 'GET' && body) throw new Error('GET requests cannot include a body.');
      return { enabled, endpoint, method, headers: parseHeaders(`${prefix}_headers`), body };
    };
    setBtnLoading(integrationsSaveButton, true);
    feedback.className = 'form-feedback';
    feedback.textContent = '';
    try {
      const closeEnabled = form.get('close_enabled') === 'on';
      const backgroundEnabled = form.get('background_enabled') === 'on';
      const close = {
        ...readApi('close', closeEnabled),
        trigger: String(form.get('close_trigger') || 'both'),
      };
      const background = {
        ...readApi('background', backgroundEnabled),
        interval_minutes: Number(form.get('background_interval') || 60),
        wifi_only: form.get('background_wifi') === 'on',
        charging: form.get('background_charging') === 'on',
      };
      const integrations = { ...(a.config_json?.integrations || {}), onboarding_close: close, background };
      const config_json = { ...(a.config_json || {}), integrations };
      await api(`/apps/${id}`, { method: 'PATCH', body: JSON.stringify({ config_json }) });
      a.config_json = config_json;
      state.apps = null;
      clearDirty(integrationsSaveButton);
      haptic(12);
      feedback.className = 'form-feedback ok';
      feedback.textContent = 'API and background settings saved for the next APK build.';
    } catch (error) {
      feedback.className = 'form-feedback err';
      feedback.textContent = error.message;
    } finally {
      setBtnLoading(integrationsSaveButton, false);
    }
  });

  el.querySelector('#firebase-form')?.addEventListener('submit', async e => {
    e.preventDefault();
    const btn = e.target.querySelector('button[type=submit]');
    const fb = el.querySelector('#firebase-feedback');
    setBtnLoading(btn, true);
    try {
      await post(`/apps/${id}/firebase`, new FormData(e.target));
      a.config_json = { ...(a.config_json || {}), notifications: { configured: true } };
      const st = el.querySelector('#firebase-status');
      if (st) { st.className = 'status'; st.textContent = '✓ Firebase connected'; }
      haptic(12);
      fb.className = 'form-feedback ok';
      fb.textContent = 'Firebase configuration saved.';
    } catch (err) {
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Notifications');
    } finally {
      setBtnLoading(btn, false);
    }
  });

  const ghForm = el.querySelector('#github-offline-form');
  const ghSaveBtn = ghForm?.querySelector('button[type=submit]');
  ghForm?.addEventListener('input', () => markDirty(ghSaveBtn));
  ghForm?.addEventListener('submit', async e => {
    e.preventDefault();
    const btn = ghSaveBtn;
    const fb = e.target.querySelector('.form-feedback');
    const form = new FormData(e.target);
    const token = String(form.get('github_token') || '').trim();
    const payload = { config_json: { ...(a.config_json || {}), offline: { ...offline, source: 'github', repository: form.get('repository'), branch: form.get('branch') || 'main', directory: form.get('directory') || '' } } };
    if (token) payload.github_token = token;
    setBtnLoading(btn, true);
    try {
      await api(`/apps/${id}`, { method: 'PATCH', body: JSON.stringify(payload) });
      a.config_json = payload.config_json;
      if (token) a.github_token_set = true;
      clearDirty(btn);
      haptic(12);
      renderAppTab('Offline', a, switchTab);
    } catch (err) {
      setBtnLoading(btn, false);
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Offline');
    }
  });

  el.querySelector('#clear-github-token')?.addEventListener('click', async () => {
    const ok = await confirmDialog({
      title: 'Remove saved GitHub token?',
      message: 'Private repository builds will need a new fine-grained token before they can fetch your offline site.',
      confirmLabel: 'Remove token',
      danger: true,
    });
    if (!ok) return;
    try {
      await api(`/apps/${id}`, { method: 'PATCH', body: JSON.stringify({ clear_github_token: true }) });
      a.github_token_set = false;
      renderAppTab('Offline', a, switchTab);
    } catch (err) {
      if (err.status === 401) return requireAuthRedirect();
      showSettingsNotification(err, a.id, 'Offline');
    }
  });

  el.querySelector('#offline-zip-form')?.addEventListener('submit', async e => {
    e.preventDefault();
    const btn = e.target.querySelector('button[type=submit]');
    const fb = e.target.querySelector('.form-feedback');
    setBtnLoading(btn, true);
    try {
      await post(`/apps/${id}/offline-site`, new FormData(e.target));
      a.config_json = { ...(a.config_json || {}), offline: { ...offline, source: 'upload' } };
      haptic(12);
      renderAppTab('Offline', a);
    } catch (err) {
      setBtnLoading(btn, false);
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Offline');
    }
  });

  const fbOfflineForm = el.querySelector('#offline-fallback-form');
  const fbOfflineSaveBtn = fbOfflineForm?.querySelector('button[type=submit]');
  fbOfflineForm?.addEventListener('input', () => markDirty(fbOfflineSaveBtn));
  fbOfflineForm?.addEventListener('submit', async e => {
    e.preventDefault();
    const btn = fbOfflineSaveBtn;
    const fb = e.target.querySelector('.form-feedback');
    const form = new FormData(e.target);
    setBtnLoading(btn, true);
    try {
      const nextCfg = { ...(a.config_json || {}), offline: { ...offline, source: 'fallback', title: form.get('title'), message: form.get('message') } };
      await api(`/apps/${id}`, { method: 'PATCH', body: JSON.stringify({ config_json: nextCfg }) });
      a.config_json = nextCfg;
      clearDirty(btn);
      haptic(12);
      fb.className = 'form-feedback ok';
      fb.textContent = 'Offline fallback saved.';
    } catch (err) {
      fb.className = 'form-feedback err';
      fb.textContent = err.message;
      showSettingsNotification(err, a.id, 'Offline');
    } finally {
      setBtnLoading(btn, false);
    }
  });
}

function slideMarkup(s = {}, i = 0) {
  const hasImage = s.image === true;
  const cardColor = /^#[0-9a-f]{6}$/i.test(s.card_color || '') ? s.card_color : '#FFFFFF';
  const layout = ['image', 'mixed', 'overlay', 'text'].includes(s.layout) ? s.layout : (hasImage ? 'mixed' : 'text');
  const imageFit = ['cover', 'contain', 'fill'].includes(s.image_fit) ? s.image_fit : 'cover';
  const imagePosition = ['top', 'center', 'bottom'].includes(s.image_position) ? s.image_position : 'center';
  const imagePositionValue = (value, fallback) => {
    const number = Number(value);
    return Number.isFinite(number) ? Math.round(Math.max(0, Math.min(100, number))) : fallback;
  };
  const imagePositionX = imagePositionValue(s.image_position_x, 50);
  const imagePositionY = imagePositionValue(
    s.image_position_y,
    imagePosition === 'top' ? 0 : imagePosition === 'bottom' ? 100 : 50,
  );
  const titleColor = /^#[0-9a-f]{6}$/i.test(s.title_color || '') ? s.title_color : '#232237';
  const descriptionColor = /^#[0-9a-f]{6}$/i.test(s.description_color || '') ? s.description_color : '#77778B';
  const textAlignment = ['left', 'center', 'right'].includes(s.text_alignment) ? s.text_alignment : 'center';
  const titleAlignment = ['left', 'center', 'right'].includes(s.title_alignment) ? s.title_alignment : textAlignment;
  const descriptionAlignment = ['left', 'center', 'right'].includes(s.description_alignment) ? s.description_alignment : textAlignment;
  const elements = Array.isArray(s.text_elements) ? s.text_elements.slice(0, 8).map((item, index) => ({
    id: typeof item?.id === 'string' && item.id ? item.id : `custom-${index + 1}`,
    text: String(item?.text || '').slice(0, 240),
    x: Math.max(4, Math.min(96, Number(item?.x ?? 50))),
    y: Math.max(4, Math.min(96, Number(item?.y ?? 50))),
    size: Math.max(10, Math.min(48, Number(item?.size ?? 20))),
    color: /^#[0-9a-f]{6}$/i.test(item?.color || '') ? item.color : '#5B4DFF',
    alignment: ['left', 'center', 'right'].includes(item?.alignment) ? item.alignment : 'center',
    bold: item?.bold === true,
  })).filter(item => item.text.trim()) : [];
  const hidden = (name, value) => `<input type="hidden" name="${name}" value="${esc(value)}">`;
  const backgroundImage = layout === 'overlay';
  const imagePickerTitle = hasImage
    ? (backgroundImage ? 'Replace background image' : 'Replace slide image')
    : (backgroundImage ? 'Add a background image' : 'Add a slide image');
  const imagePickerHelp = backgroundImage
    ? 'Full-screen backdrop · PNG, JPG or WebP'
    : 'Optional · PNG, JPG or WebP';
  return `<article class="slide-editor" draggable="true" data-source-index="${i}" data-image-enabled="${hasImage}">
    <div class="slide-top">
      <button type="button" class="slide-select" data-select-slide aria-current="false"><span class="slide-number">SLIDE ${String(i + 1).padStart(2, '0')}</span><strong data-slide-title>${esc(s.title || 'Untitled slide')}</strong><small>Tap to edit this slide</small></button>
      <div class="slide-tools"><button type="button" class="secondary" data-move="up" aria-label="Move slide up">↑</button><button type="button" class="secondary" data-move="down" aria-label="Move slide down">↓</button><button type="button" class="danger" data-remove aria-label="Remove slide">×</button></div>
    </div>
    <details class="slide-options"><summary>Slide content, image & card settings</summary><div class="slide-fields">
      <div class="field"><label>Headline</label><input name="title" value="${esc(s.title || '')}" maxlength="80" placeholder="A short, welcoming headline"></div>
      <div class="field"><label>Supporting text</label><textarea name="description" rows="3" maxlength="240" placeholder="Tell people what makes your app special">${esc(s.description || '')}</textarea></div>
      <div class="field"><label>Slide composition</label><select name="layout"><option value="mixed" ${layout === 'mixed' ? 'selected' : ''}>Image + text</option><option value="overlay" ${layout === 'overlay' ? 'selected' : ''}>Full-screen background + text</option><option value="image" ${layout === 'image' ? 'selected' : ''}>Image only</option><option value="text" ${layout === 'text' ? 'selected' : ''}>Text only</option></select></div>
      <label class="skip-setting"><input name="show_skip" type="checkbox" ${s.show_skip === false ? '' : 'checked'}><span><b>Show Skip on this page</b><small>The screen-wide Skip setting can still hide it everywhere.</small></span></label>
      <div class="field"><label>Continue label for this page</label><input name="button_label" value="${esc(s.button_label || '')}" maxlength="32" placeholder="Use the default label"></div>
      <div class="field"><label>Default text alignment</label><select name="text_alignment"><option value="left" ${textAlignment === 'left' ? 'selected' : ''}>Left aligned</option><option value="center" ${textAlignment === 'center' ? 'selected' : ''}>Centered</option><option value="right" ${textAlignment === 'right' ? 'selected' : ''}>Right aligned</option></select></div>
      <label class="slide-image-picker"><input type="file" name="image" accept="image/png,image/jpeg,image/webp"><span>＋</span><span><b data-image-picker-title>${imagePickerTitle}</b><small data-image-picker-help>${imagePickerHelp}</small></span></label>
      <div class="field"><label>Image fit</label><select name="image_fit"><option value="cover" ${imageFit === 'cover' ? 'selected' : ''}>Fill frame · crop edges</option><option value="contain" ${imageFit === 'contain' ? 'selected' : ''}>Fit whole image</option><option value="fill" ${imageFit === 'fill' ? 'selected' : ''}>Stretch to frame</option></select></div>
      <div class="field image-position-control"><label>Horizontal focus · <span data-image-x-label>${imagePositionX}%</span></label><input name="image_position_x" type="range" min="0" max="100" value="${imagePositionX}" ${imageFit === 'fill' ? 'disabled' : ''}></div>
      <div class="field image-position-control"><label>Vertical focus · <span data-image-y-label>${imagePositionY}%</span></label><input name="image_position_y" type="range" min="0" max="100" value="${imagePositionY}" ${imageFit === 'fill' ? 'disabled' : ''}></div>
      <small class="image-position-help">${imageFit === 'fill' ? 'Positioning is unavailable when the image is stretched to fill.' : 'Drag the image in the preview or adjust its horizontal and vertical focus.'}</small>
      <div class="field"><label>Card background</label><div class="color-setting"><input name="card_color" type="color" value="${cardColor}"><span>Slide card color</span></div></div>
      <div class="field"><label>Card corner radius · <span data-radius-label>${Number(s.card_radius ?? 24)}px</span></label><input name="card_radius" type="range" min="0" max="40" value="${Number(s.card_radius ?? 24)}"></div>
      <div class="field"><label>Card width · <span data-card-width-label>${Number(s.card_width ?? 88)}%</span></label><input name="card_width" type="range" min="40" max="100" value="${Number(s.card_width ?? 88)}"></div>
      <div class="field"><label>Card height · <span data-card-height-label>${Number(s.card_height ?? 78)}%</span></label><input name="card_height" type="range" min="40" max="100" value="${Number(s.card_height ?? 78)}"></div>
      <label class="skip-setting"><input name="card_shadow" type="checkbox" ${s.card_shadow === false ? '' : 'checked'}><span><b>Soft card shadow</b><small>Lift this slide off the canvas.</small></span></label>
    </div></details>
    ${hidden('title_size', Math.max(10, Math.min(48, Number(s.title_size ?? 25))))}${hidden('title_color', titleColor)}${hidden('title_x', Math.max(4, Math.min(96, Number(s.title_x ?? 50))))}${hidden('title_y', Math.max(4, Math.min(96, Number(s.title_y ?? (layout === 'text' ? 38 : 60)))))}
    ${hidden('title_alignment', titleAlignment)}<input type="checkbox" name="title_bold" ${s.title_bold === false ? '' : 'checked'} hidden>
    ${hidden('description_size', Math.max(10, Math.min(48, Number(s.description_size ?? 15))))}${hidden('description_color', descriptionColor)}${hidden('description_x', Math.max(4, Math.min(96, Number(s.description_x ?? 50))))}${hidden('description_y', Math.max(4, Math.min(96, Number(s.description_y ?? (layout === 'text' ? 65 : 83)))))}
    ${hidden('description_alignment', descriptionAlignment)}<input type="checkbox" name="description_bold" ${s.description_bold === true ? 'checked' : ''} hidden>
    ${hidden('text_elements', JSON.stringify(elements))}
  </article>`;
}

// ── Product Tour (Auth-aware!) ──────────────────────────────────────────────
const tourSteps = [
  ['Add your website', 'Enter your site name, secure URL, and Android package identifier.'],
  ['Verify ownership', 'Place the generated verification file at your domain root and check it in the dashboard.'],
  ['Customize your app', 'Upload a launcher icon, choose a splash screen, and add onboarding slides.'],
  ['Configure notifications', 'Connect your Firebase Android configuration to prepare push notifications.'],
  ['Build locally', 'Generate the APK on your own computer with the A-LEX CLI.'],
];

function tour() {
  let step = 0;
  const signedIn = !!state.user;
  const finishHref = signedIn ? '/dashboard' : '/register';
  const finishText = signedIn ? 'Back to My Apps' : 'Get started';
  const paint = () => {
    const [title, desc] = tourSteps[step];
    const tag = signedIn ? 'section' : 'main';
    const body = `<${tag} class="tour-wrap">
      ${signedIn ? '' : `<div class="tour-head"><a class="brand" href="/" aria-label="A-LEX home"><img class="brand-logo" src="/static/logo.svg" alt="A-LEX"></a><a class="button secondary" href="/register">Get started</a></div>`}
      <div class="tour-stage"><img src="${gif(['hero-demo', 'ownership', 'splash', 'notifications', 'build'][step])}" alt="${esc(title)}"></div>
      <div class="tour-caption"><div class="eyebrow">Step ${step + 1} of ${tourSteps.length}</div><h1>${title}</h1><p>${desc}</p></div>
      <div class="tour-controls">
        <button class="secondary" id="prev" ${step === 0 ? 'disabled' : ''}>← Previous</button>
        <div class="dots">${tourSteps.map((_, i) => `<span class="dot ${i === step ? 'on' : ''}" data-step="${i}"></span>`).join('')}</div>
        <button id="next">${step === tourSteps.length - 1 ? finishText : 'Next <span class="btn-arrow">→</span>'}</button>
      </div>
    </${tag}>`;
    root.innerHTML = signedIn ? shell(body, 'Product tour') : body;
    if (signedIn) wireShell();
    document.querySelector('#prev').onclick = () => { step = Math.max(0, step - 1); paint(); };
    document.querySelector('#next').onclick = () => { if (step < tourSteps.length - 1) { step++; paint(); } else navigate(finishHref); };
    document.querySelectorAll('.dot').forEach(d => { d.onclick = () => { step = Number(d.dataset.step); paint(); }; });
  };
  paint();
}

// ── CLI Guide ───────────────────────────────────────────────────────────────
async function cliGuide() {
  if (!state.user) return requireAuthRedirect();
  const commands = [
    ['Open dashboard', 'alex --web'],
    ['Open documentation', 'alex docs'],
    ['Sign in', 'alex login'],
    ['List shared apps', 'alex apps'],
    ['Create an app', 'alex init --url "https://example.com" --name "Example" --package com.example.site'],
    ['Verify website ownership', 'alex verify --app-id "<APP_ID>"'],
    ['Set app icon', 'alex icon --app-id "<APP_ID>" --src "logo.png"'],
    ['Build Android APK locally', 'alex build --platform android --app-id "<APP_ID>"'],
    ['Build iOS project/IPA', 'alex build --platform ios --app-id "<APP_ID>"'],
  ];
  root.innerHTML = shell(`
    <div class="page-head"><div><h1>Use the A-LEX CLI</h1><p>Manage your shared apps and build for Android or iOS on your own computer.</p></div></div>
    <section class="panel cli-intro"><h2>Set up this computer</h2><p>The CLI is preconfigured with the API server from the root <code>server.txt</code>; no URL or <code>.env</code> setup is needed. Run <code>alex register</code> or <code>alex login</code>; the CLI prompts for your email and masked password. It saves a session token, never your password.</p><p>Use <code>alex --web</code> to open this dashboard from the terminal. Android tools are downloaded automatically on the first APK build. iOS builds generate an Xcode project; signing an IPA requires macOS, Xcode, and an Apple Developer Team ID.</p></section>
    <section class="panel"><h2>Common commands</h2><p>Replace <code>&lt;APP_ID&gt;</code> with an ID from <code>alex apps</code>. APKs, IPAs, generated projects, and signing keys remain on the computer that builds them.</p><div class="cli-command-list">${commands.map(([label, command], index) => `<article class="cli-command-card"><strong>${label}</strong><div class="cli-command-row"><pre><code>${esc(command)}</code></pre><button type="button" class="icon-btn cli-copy-btn" data-cli-copy="${index}" title="Copy command" aria-label="Copy ${esc(label)} command">${icons.copy}</button></div></article>`).join('')}</div></section>
  `, 'CLI Guide');
  wireShell();
  document.querySelectorAll('[data-cli-copy]').forEach(button => {
    button.addEventListener('click', async () => {
      const command = commands[Number(button.dataset.cliCopy)]?.[1];
      if (!command) return;
      haptic(8);
      await navigator.clipboard.writeText(command);
      button.classList.add('is-copied');
      button.innerHTML = icons.check;
      setTimeout(() => { button.classList.remove('is-copied'); button.innerHTML = icons.copy; }, 1500);
    });
  });
}

async function docs() {
  root.innerHTML = shell(`
    <div class="docs-page">
      <header class="docs-hero">
        <div class="docs-hero-copy">
          <span class="docs-eyebrow">${icons.book} A-LEX DEVELOPER GUIDE</span>
          <h1>Build with clarity.</h1>
          <p>One place to understand the build tools, configure your app, and solve common issues.</p>
        </div>
        <div class="docs-search-wrap">
          <label class="docs-search" for="docs-search-input">
            <span aria-hidden="true">${icons.search}</span>
            <input id="docs-search-input" type="search" placeholder="Search docs: Gradle, SDK, signing, settings…" autocomplete="off" aria-controls="docs-search-results">
            <kbd>/</kbd>
          </label>
          <div class="docs-search-results" id="docs-search-results" role="listbox" aria-label="Documentation search results" hidden></div>
          <p class="docs-search-hint">Search article titles and topics. Press Enter to open the first match.</p>
        </div>
      </header>
      <div class="docs-layout">
        <aside class="docs-sidebar" aria-label="Documentation navigation">
          <span class="docs-sidebar-title">GUIDE CONTENTS</span>
          <nav class="docs-nav">
            ${docsSections.map(section => `<button type="button" class="docs-nav-link" data-doc-jump="${section.id}"><span>${esc(section.category)}</span><strong>${esc(section.title)}</strong></button>`).join('')}
          </nav>
          <div class="docs-sidebar-note"><span class="docs-sidebar-note-icon">${icons.terminal}</span><div><b>Prefer the terminal?</b><p>Run <code>alex docs</code> to open this guide from the CLI.</p></div></div>
        </aside>
        <div class="docs-content">
          <section class="docs-overview" aria-label="Documentation overview">
            <div><span class="docs-overview-icon">${icons.phone}</span><b>2 build targets</b><span>Android APK · iOS project/IPA</span></div>
            <div><span class="docs-overview-icon">${icons.terminal}</span><b>Local builds</b><span>Tools and artifacts stay on your computer</span></div>
            <div><span class="docs-overview-icon">${icons.sparkles}</span><b>Practical guidance</b><span>Versions, defaults, and fixes explained</span></div>
          </section>
          ${docsSections.map((section, index) => `
            <article class="docs-article" id="docs-${section.id}" data-doc-section="${section.id}">
              <div class="docs-article-heading">
                <span class="docs-article-number">${String(index + 1).padStart(2, '0')}</span>
                <div><span class="docs-kicker">${esc(section.category)}</span><h2>${esc(section.title)}</h2><p>${esc(section.summary)}</p></div>
              </div>
              <div class="docs-article-body">${section.content}</div>
            </article>
          `).join('')}
          <footer class="docs-footer"><span>A-LEX documentation</span><span>Build locally. Keep control of your app.</span></footer>
        </div>
      </div>
    </div>
  `, 'Documentation');
  wireShell();
  const search = document.querySelector('#docs-search-input');
  const results = document.querySelector('#docs-search-results');
  const searchMatches = () => {
    const query = search.value.trim().toLowerCase();
    const matches = query
      ? docsSections.filter(section => docsSearchText(section).includes(query))
      : [];
    results.hidden = !query;
    results.innerHTML = query
      ? matches.length
        ? matches.map((section, index) => `<button type="button" class="docs-search-result" role="option" aria-selected="${index === 0}" data-doc-result="${section.id}"><span>${esc(section.category)}</span><strong>${esc(section.title)}</strong><small>${esc(section.summary)}</small></button>`).join('')
        : `<p class="docs-search-empty">No guide sections match “${esc(query)}”. Try a tool name such as Gradle, Xcode, or SDK.</p>`
      : '';
    document.querySelectorAll('[data-doc-section]').forEach(article => {
      article.hidden = Boolean(query) && !matches.some(section => `docs-${section.id}` === article.id);
    });
    document.querySelectorAll('[data-doc-jump]').forEach(button => {
      button.hidden = Boolean(query) && !matches.some(section => section.id === button.dataset.docJump);
    });
  };
  const jumpToSection = (id, updateUrl = true) => {
    const section = document.getElementById(`docs-${id}`);
    if (!section) return;
    search.value = '';
    searchMatches();
    if (updateUrl) {
      const url = new URL(location.href);
      url.searchParams.set('section', id);
      history.replaceState(null, '', url.pathname + url.search);
    }
    section.scrollIntoView({ behavior: 'smooth', block: 'start' });
    section.classList.add('docs-article-arrival');
    window.setTimeout(() => section.classList.remove('docs-article-arrival'), 1400);
  };
  search.addEventListener('input', searchMatches);
  search.addEventListener('keydown', event => {
    if (event.key === 'Escape') {
      search.value = '';
      searchMatches();
      search.blur();
    } else if (event.key === 'Enter') {
      const firstMatch = results.querySelector('[data-doc-result]');
      if (firstMatch) jumpToSection(firstMatch.dataset.docResult);
    }
  });
  results.addEventListener('click', event => {
    const result = event.target.closest('[data-doc-result]');
    if (result) jumpToSection(result.dataset.docResult);
  });
  document.querySelectorAll('[data-doc-jump]').forEach(button => {
    button.addEventListener('click', () => jumpToSection(button.dataset.docJump));
  });
  const requestedSection = new URLSearchParams(location.search).get('section');
  if (requestedSection) requestAnimationFrame(() => jumpToSection(requestedSection, false));
}

// ── Settings ────────────────────────────────────────────────────────────────
async function settings() {
  if (!state.user) return requireAuthRedirect();
  root.innerHTML = shell(`
    <div class="page-head"><div><h1>Settings</h1><p>Manage your A-LEX account and appearance.</p></div></div>
    <section class="panel appearance-panel">
      <div class="appearance-heading"><span class="appearance-icon">${icons.sparkles}</span><div><h2>Appearance</h2><p>Choose how A-LEX looks on this device.</p></div></div>
      <div class="theme-picker" role="group" aria-label="Color theme">
        <button type="button" class="theme-option" data-theme-choice="system" aria-pressed="false"><span class="theme-option-icon">◐</span><span><b>System</b><small>Follow your computer</small></span></button>
        <button type="button" class="theme-option" data-theme-choice="light" aria-pressed="false"><span class="theme-option-icon">☀</span><span><b>Light</b><small>Always use light mode</small></span></button>
        <button type="button" class="theme-option" data-theme-choice="dark" aria-pressed="false"><span class="theme-option-icon">☾</span><span><b>Dark</b><small>Always use dark mode</small></span></button>
      </div>
      <p class="theme-preference-note" id="theme-preference-note" aria-live="polite"></p>
    </section>
    <section class="panel">
      <h2>Account</h2>
      <p>Signed in as <b>${esc(state.user.email)}</b></p>
      <p>Session cookies expire after 30 days.</p>
      <button class="danger" id="logout-now">Log out</button>
    </section>
  `, 'Settings');
  wireShell();
  const updateThemeOptions = () => {
    document.querySelectorAll('[data-theme-choice]').forEach(button => {
      button.setAttribute('aria-pressed', String(button.dataset.themeChoice === themePreference));
    });
    const mode = themePreference === 'system' ? `System preference (${systemThemeQuery.matches ? 'dark' : 'light'} right now)` : `${themePreference[0].toUpperCase()}${themePreference.slice(1)} mode`;
    document.querySelector('#theme-preference-note').textContent = `Saved on this device · ${mode}`;
  };
  document.querySelectorAll('[data-theme-choice]').forEach(button => {
    button.addEventListener('click', () => {
      applyTheme(button.dataset.themeChoice, true);
      updateThemeOptions();
    });
  });
  updateThemeOptions();
  document.querySelector('#logout-now').onclick = signOut;
}

// ── Route Dispatcher ────────────────────────────────────────────────────────
async function route() {
  await ensureSession();
  const path = location.pathname;
  if (path === '/tour') return tour();
  if (path === '/login') return authPage(false);
  if (path === '/register') return authPage(true);
  if (path === '/dashboard') return dashboard();
  if (path === '/settings') return settings();
  if (path === '/cli') return cliGuide();
  if (path === '/docs') return docs();
  const match = path.match(/^\/app\/([^/]+)$/);
  if (match) return appPage(decodeURIComponent(match[1]));
  landing();
}

// ── Boot with optional MSW mocking ──────────────────────────────────────────
// MSW auto-enables only on the local frontend dev server (:4173) or via ?mock=1.
// Real `alex --web` runs on a random loopback port and excludes mock files via rust-embed.
async function boot() {
  const params = new URLSearchParams(location.search);
  if (params.get('mock') === '0') localStorage.setItem('ALEX_API_MOCKING', 'false');
  else if (params.get('mock') === '1') localStorage.setItem('ALEX_API_MOCKING', 'true');
  const isDevServer = ['127.0.0.1', 'localhost'].includes(location.hostname) && location.port === '4173';
  const mockPref = localStorage.getItem('ALEX_API_MOCKING');
  const shouldMock = mockPref === 'true' || (mockPref !== 'false' && isDevServer);
  if (shouldMock) {
    try {
      const { startMocking } = await import('/static/js/mocks.bundle.js');
      await startMocking();
    } catch (err) {
      console.warn('[A-LEX] MSW mocking could not start:', err);
    }
  }
  if (!shouldMock) {
    const pingServer = async () => {
      if (!['/dashboard', '/login', '/register'].includes(location.pathname) || document.visibilityState !== 'visible') return;
      try {
        const response = await fetch('/api/health', { cache: 'no-store', credentials: 'omit' });
        if (!response.ok) console.warn(`[A-LEX] API heartbeat failed (${response.status}).`);
      } catch (err) {
        console.warn('[A-LEX] API heartbeat could not reach the server:', err);
      }
    };
    pingServer();
    window.setInterval(pingServer, 2 * 60 * 1000);
    document.addEventListener('visibilitychange', pingServer);
  }
  route();
}
boot();
