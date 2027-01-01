import { http, HttpResponse, delay } from 'msw';

const STORAGE_KEY = 'alex_msw_state_v1';

// 1x1 transparent/brand-colored PNG data URLs or clean SVG placeholders
const makeSvgBlob = (label, bg = '#5B4DFF', fg = '#FFFFFF') => {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">
    <rect width="512" height="512" rx="96" fill="${bg}"/>
    <text x="50%" y="52%" dominant-baseline="middle" text-anchor="middle" fill="${fg}" font-family="system-ui, sans-serif" font-size="140" font-weight="800">${label}</text>
  </svg>`;
  return new Blob([svg], { type: 'image/svg+xml' });
};

const defaultState = () => ({
  user: {
    id: '00000000-0000-4000-8000-000000000001',
    email: 'demo@a-lex.dev',
  },
  apps: [
    {
      id: 'a1b2c3d4-1111-4222-8333-000000000001',
      name: 'Acme Journal',
      package: 'com.acme.journal',
      url: 'https://acme-journal.example.com/',
      verified: true,
      verify_token: '0123456789abcdef0123456789abcdef',
      verify_file: 'alex-verify-0123456789abcdef0123456789abcdef.txt',
      icon_path: 'mysql:icon.png',
      github_token_set: false,
      created_at: '2026-12-28 10:15:00',
      config_json: {
        splash: {
          type: 'slideshow',
          duration: 2200,
          image: true,
          image_source: 'site-hero',
          show_site_icon: true,
          show_text: true,
        },
        site_metadata: {
          title: 'Acme Journal',
          description: 'Independent stories, essays, and weekly dispatches.',
          icon_available: true,
          hero_available: true,
        },
        onboarding_settings: {
          primary_color: '#5B4DFF',
          secondary_color: '#475569',
          background: '#FAF9FF',
          button_color_source: 'primary',
          button_color: '#5B4DFF',
          button_text_color: '#FFFFFF',
          button_style: 'filled',
          button_radius: 12,
          button_width: 68,
          button_text_size: 15,
          button_label: 'Continue',
          finish_label: 'Start reading',
          button_x: 50,
          button_y: 88,
          show_skip: true,
          use_cards: true,
        },
        onboarding: [
          {
            title: 'Welcome to Acme Journal',
            description: 'Read every issue in a calm, distraction-free mobile app.',
            layout: 'mixed',
            image: true,
            image_fit: 'cover',
            image_position: 'center',
            text_alignment: 'center',
            card_color: '#FFFFFF',
            card_radius: 24,
            card_shadow: true,
          },
          {
            title: 'Works offline too',
            description: 'Keep browsing even when your connection drops.',
            layout: 'text',
            image: false,
            image_fit: 'cover',
            image_position: 'center',
            text_alignment: 'center',
            card_color: '#FFFFFF',
            card_radius: 24,
            card_shadow: true,
          },
        ],
        notifications: { configured: true },
        offline: {
          source: 'fallback',
          title: "You're offline",
          message: 'Reconnect to the internet to load the latest stories.',
        },
      },
    },
    {
      id: 'b2c3d4e5-2222-4333-8444-000000000002',
      name: 'Studio Portfolio',
      package: 'dev.studio.portfolio',
      url: 'https://studio.example.com/',
      verified: false,
      verify_token: 'fedcba9876543210fedcba9876543210',
      verify_file: 'alex-verify-fedcba9876543210fedcba9876543210.txt',
      icon_path: null,
      github_token_set: false,
      created_at: '2026-12-30 14:40:00',
      config_json: {
        splash: {
          type: 'static',
          duration: 1800,
          image: false,
          show_text: true,
          show_site_icon: false,
        },
        site_metadata: {
          title: 'Studio Portfolio',
          description: 'Selected design and engineering work.',
          icon_available: true,
          hero_available: false,
        },
        onboarding: [],
        notifications: false,
        offline: {
          source: 'fallback',
          title: "You're offline",
          message: 'Reconnect to the internet and try again.',
        },
      },
    },
  ],
});

function loadState() {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) return JSON.parse(raw);
  } catch {}
  const initial = defaultState();
  saveState(initial);
  return initial;
}

function saveState(state) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {}
}

// In-memory store for uploaded media blobs during the session
const mediaStore = new Map();

function requireUser(state) {
  if (!state.user) {
    return HttpResponse.json({ error: 'authentication required' }, { status: 401 });
  }
  return null;
}

function findApp(state, id) {
  return state.apps.find((a) => a.id === id);
}

function randomHex(len) {
  const bytes = new Uint8Array(len / 2);
  crypto.getRandomValues(bytes);
  return [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('');
}

export const handlers = [
  http.get('/api/health', () => HttpResponse.json({ status: 'ok' })),

  http.post('/api/register', async ({ request }) => {
    await delay(150);
    const body = await request.json().catch(() => ({}));
    if (!body.email || !body.email.includes('@') || !body.password || body.password.length < 10) {
      return HttpResponse.json(
        { error: 'enter a valid email and a password of at least 10 characters' },
        { status: 400 }
      );
    }
    const state = loadState();
    state.user = {
      id: crypto.randomUUID(),
      email: body.email.trim().toLowerCase(),
    };
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),

  http.post('/api/login', async ({ request }) => {
    await delay(150);
    const body = await request.json().catch(() => ({}));
    if (!body.email || !body.password) {
      return HttpResponse.json({ error: 'invalid email or password' }, { status: 401 });
    }
    const state = loadState();
    state.user = {
      id: state.user?.id || '00000000-0000-4000-8000-000000000001',
      email: body.email.trim().toLowerCase(),
    };
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),

  http.post('/api/logout', async () => {
    await delay(100);
    const state = loadState();
    state.user = null;
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),

  http.get('/api/me', async () => {
    await delay(80);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    return HttpResponse.json(state.user);
  }),

  http.get('/api/apps', async () => {
    await delay(120);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    return HttpResponse.json({ apps: state.apps });
  }),

  http.post('/api/apps', async ({ request }) => {
    await delay(200);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const body = await request.json().catch(() => ({}));
    if (!body.name?.trim() || !body.package?.includes('.') || !body.url) {
      return HttpResponse.json(
        { error: 'enter a valid app name, website URL, and Android package ID' },
        { status: 400 }
      );
    }
    const id = crypto.randomUUID();
    const token = randomHex(32);
    const app = {
      id,
      name: body.name.trim(),
      package: body.package.trim(),
      url: body.url.trim(),
      verified: false,
      verify_token: token,
      verify_file: `alex-verify-${token}.txt`,
      icon_path: null,
      github_token_set: false,
      created_at: new Date().toISOString().slice(0, 19).replace('T', ' '),
      config_json: {
        splash: {
          type: 'static',
          duration: 1800,
          image: false,
          show_text: false,
          show_site_icon: false,
        },
        site_metadata: {
          title: body.name.trim(),
          description: body.description || 'Fetched website defaults (mocked locally).',
          icon_available: true,
          hero_available: true,
        },
        onboarding: [],
        notifications: false,
        offline: {
          source: 'fallback',
          title: "You're offline",
          message: 'Reconnect to the internet and try again.',
        },
      },
    };
    state.apps.unshift(app);
    saveState(state);
    return HttpResponse.json({ id, metadata_warning: null });
  }),

  http.get('/api/apps/:id', async ({ params }) => {
    await delay(80);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    return HttpResponse.json(app);
  }),

  http.patch('/api/apps/:id', async ({ params, request }) => {
    await delay(120);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    const body = await request.json().catch(() => ({}));
    if (body.name !== undefined) app.name = body.name.trim();
    if (body.package !== undefined) app.package = body.package.trim();
    if (body.url !== undefined) app.url = body.url.trim();
    if (body.config_json !== undefined) app.config_json = body.config_json;
    if (body.clear_github_token) app.github_token_set = false;
    else if (body.github_token) app.github_token_set = true;
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),

  http.delete('/api/apps/:id', async ({ params }) => {
    await delay(100);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    state.apps = state.apps.filter((a) => a.id !== params.id);
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),

  http.get('/api/apps/:id/verification-file', async ({ params }) => {
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    return new HttpResponse(app.verify_token, {
      headers: {
        'Content-Type': 'text/plain; charset=utf-8',
        'Content-Disposition': `attachment; filename="${app.verify_file}"`,
        'Cache-Control': 'no-store',
      },
    });
  }),

  http.post('/api/apps/:id/verify', async ({ params }) => {
    await delay(250);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    app.verified = true;
    saveState(state);
    return HttpResponse.json({ verified: true });
  }),

  http.get('/api/apps/:id/icon', async ({ params }) => {
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app icon not found' }, { status: 404 });
    const blob =
      mediaStore.get(`${params.id}:icon`) ||
      makeSvgBlob((app.name || 'A').slice(0, 1).toUpperCase());
    return new HttpResponse(blob, {
      headers: { 'Content-Type': blob.type || 'image/svg+xml' },
    });
  }),

  http.post('/api/apps/:id/icon', async ({ params, request }) => {
    await delay(150);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    const form = await request.formData();
    const file = form.get('icon');
    if (file instanceof Blob) {
      mediaStore.set(`${params.id}:icon`, file);
    }
    app.icon_path = 'mysql:icon.png';
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),

  http.post('/api/apps/:id/icon/use-site', async ({ params }) => {
    await delay(120);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    app.icon_path = 'mysql:customization/site-logo.png';
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),

  http.post('/api/apps/:id/site-defaults', async ({ params }) => {
    await delay(250);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    app.config_json = {
      ...(app.config_json || {}),
      site_metadata: {
        title: app.name,
        description: `Refreshed defaults for ${app.url}`,
        icon_available: true,
        hero_available: true,
      },
    };
    saveState(state);
    return HttpResponse.json({ warning: null });
  }),

  http.get('/api/apps/:id/media/:name', async ({ params }) => {
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    const key = `${params.id}:media:${params.name}`;
    const stored = mediaStore.get(key);
    if (stored) {
      return new HttpResponse(stored, {
        headers: { 'Content-Type': stored.type || 'image/png' },
      });
    }
    const label =
      params.name === 'site-logo'
        ? (app.name || 'A').slice(0, 1).toUpperCase()
        : params.name === 'site-hero'
          ? 'HERO'
          : params.name.toUpperCase();
    const bg = params.name === 'site-hero' ? '#2F278B' : '#5B4DFF';
    const blob = makeSvgBlob(label, bg);
    return new HttpResponse(blob, {
      headers: { 'Content-Type': 'image/svg+xml' },
    });
  }),

  http.post('/api/apps/:id/media/:name', async ({ params, request }) => {
    await delay(150);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const form = await request.formData();
    const file = form.get('image');
    if (file instanceof Blob) {
      mediaStore.set(`${params.id}:media:${params.name}`, file);
    }
    return HttpResponse.json({ ok: true });
  }),

  http.post('/api/apps/:id/offline-site', async ({ params }) => {
    await delay(180);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    app.config_json = {
      ...(app.config_json || {}),
      offline: { ...(app.config_json?.offline || {}), source: 'upload' },
    };
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),

  http.post('/api/apps/:id/firebase', async ({ params }) => {
    await delay(180);
    const state = loadState();
    const unauth = requireUser(state);
    if (unauth) return unauth;
    const app = findApp(state, params.id);
    if (!app) return HttpResponse.json({ error: 'app not found' }, { status: 404 });
    app.config_json = {
      ...(app.config_json || {}),
      notifications: { configured: true },
    };
    saveState(state);
    return HttpResponse.json({ ok: true });
  }),
];
