import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';

const REPO_ROOT = path.resolve(__dirname, '..');

function readRepoFile(relPath: string): string {
  return fs.readFileSync(path.join(REPO_ROOT, relPath), 'utf8');
}

function walkFiles(dir: string, predicate: (filePath: string) => boolean): string[] {
  const results: string[] = [];
  if (!fs.existsSync(dir)) return results;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkFiles(full, predicate));
    } else if (predicate(full)) {
      results.push(full);
    }
  }
  return results;
}

function stripCssComments(css: string): string {
  return css.replace(/\/\*[\s\S]*?\*\//g, '');
}

function stripHtmlComments(html: string): string {
  return html.replace(/<!--[\s\S]*?-->/g, '');
}

/**
 * Strip `//` and `/* ... *\/` comments from JS/TS source while leaving string
 * literals intact so URLs like `http://...` inside quotes are preserved.
 */
function stripJsComments(source: string): string {
  let out = '';
  let i = 0;
  let quote: '"' | "'" | '`' | null = null;
  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1];
    if (quote) {
      out += ch;
      if (ch === '\\' && i + 1 < source.length) {
        out += next;
        i += 2;
        continue;
      }
      if (ch === quote) quote = null;
      i += 1;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === '`') {
      quote = ch;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === '/' && next === '/') {
      i += 2;
      while (i < source.length && source[i] !== '\n') i += 1;
      continue;
    }
    if (ch === '/' && next === '*') {
      i += 2;
      while (i + 1 < source.length && !(source[i] === '*' && source[i + 1] === '/')) {
        if (source[i] === '\n') out += '\n';
        i += 1;
      }
      i += 2;
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

function extractScriptContent(vueSource: string): string {
  const blocks: string[] = [];
  const re = /<script\b[^>]*>([\s\S]*?)<\/script>/gi;
  for (const match of vueSource.matchAll(re)) {
    blocks.push(match[1]);
  }
  return blocks.join('\n');
}

function extractTemplateContent(vueSource: string): string {
  const startMatch = /<template\b[^>]*>/i.exec(vueSource);
  if (!startMatch) return '';
  const endIdx = vueSource.toLowerCase().lastIndexOf('</template>');
  if (endIdx <= startMatch.index) return '';
  return vueSource.slice(startMatch.index + startMatch[0].length, endIdx);
}

function parseCargoDepVersion(cargoToml: string, crateName: string): string | null {
  let inDependencies = false;
  for (const rawLine of cargoToml.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    if (line.startsWith('[')) {
      inDependencies = line === '[dependencies]';
      continue;
    }
    if (!inDependencies) continue;
    const escaped = crateName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const simpleMatch = new RegExp(`^${escaped}\\s*=\\s*"([^"]+)"`).exec(line);
    if (simpleMatch) return simpleMatch[1];
    const tableMatch = new RegExp(`^${escaped}\\s*=\\s*\\{[^}]*\\bversion\\s*=\\s*"([^"]+)"`).exec(line);
    if (tableMatch) return tableMatch[1];
  }
  return null;
}

function parseCssBlockVars(cssWithoutComments: string, selectorRegex: RegExp): Record<string, string> {
  const match = selectorRegex.exec(cssWithoutComments);
  if (!match) return {};
  const body = match[1];
  const vars: Record<string, string> = {};
  for (const decl of body.matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/gi)) {
    vars[decl[1].trim().toLowerCase()] = decl[2].trim().toLowerCase();
  }
  return vars;
}

function hasImportFrom(code: string, specifier: string, symbol?: string): boolean {
  const escapedSpec = specifier.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  if (!symbol) {
    const re = new RegExp(
      `\\b(?:import|export)\\s+(?!\\()[\\s\\S]*?\\bfrom\\s*['"]${escapedSpec}['"]|` +
        `\\bimport\\s*['"]${escapedSpec}['"]|` +
        `\\bimport\\s*\\(\\s*['"]${escapedSpec}['"]\\s*\\)`,
    );
    return re.test(code);
  }
  const escapedSym = symbol.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const namedRe = new RegExp(
    `\\bimport\\s+(?:type\\s+)?\\{([^}]*)\\}\\s*from\\s*['"]${escapedSpec}['"]`,
    'g',
  );
  for (const match of code.matchAll(namedRe)) {
    const specifiers = match[1].split(',').map((s) => s.trim());
    if (specifiers.some((s) => new RegExp(`^(?:type\\s+)?${escapedSym}(?:\\s+as\\s+\\w+)?$`).test(s))) {
      return true;
    }
  }
  return false;
}

function hasStaticImportEndingWith(code: string, suffix: string): boolean {
  const escaped = suffix.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const re = new RegExp(
    `\\bimport\\s+(?!\\()[^;]*?\\bfrom\\s*['"][^'"]*${escaped}['"]|\\bimport\\s*['"][^'"]*${escaped}['"]`,
  );
  return re.test(code);
}

function hasLazyDefineAsyncComponent(code: string, suffix: string): boolean {
  if (!/\bdefineAsyncComponent\s*\(/.test(code)) return false;
  const escaped = suffix.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const dynamicImportRe = new RegExp(`import\\s*\\(\\s*['"][^'"]*${escaped}['"]\\s*\\)`);
  if (!dynamicImportRe.test(code)) return false;

  // Accept inline `defineAsyncComponent(() => import('...'))` or
  // `defineAsyncComponent({ loader: () => import('...') })` as well as the
  // hoisted `const loadX = () => import('...'); defineAsyncComponent({ loader: loadX })` pattern.
  const inlineRe = new RegExp(
    `defineAsyncComponent\\s*\\([\\s\\S]*?import\\s*\\(\\s*['"][^'"]*${escaped}['"]\\s*\\)`,
  );
  if (inlineRe.test(code)) return true;

  const loaderVarRe = new RegExp(
    `const\\s+(\\w+)\\s*=\\s*\\(\\)\\s*=>\\s*import\\s*\\(\\s*['"][^'"]*${escaped}['"]\\s*\\)`,
  );
  const loaderMatch = loaderVarRe.exec(code);
  if (!loaderMatch) return false;
  const loaderName = loaderMatch[1];
  const usageRe = new RegExp(
    `defineAsyncComponent\\s*\\(\\s*(?:${loaderName}\\b|\\{[\\s\\S]*?\\bloader\\s*:\\s*${loaderName}\\b)`,
  );
  return usageRe.test(code);
}

function hasCapabilityPermission(node: unknown, target: string): boolean {
  if (typeof node === 'string') return node === target;
  if (Array.isArray(node)) return node.some((item) => hasCapabilityPermission(item, target));
  if (node && typeof node === 'object') {
    const obj = node as Record<string, unknown>;
    if (obj.identifier === target) return true;
    return Object.values(obj).some((v) => hasCapabilityPermission(v, target));
  }
  return false;
}

const SHARED_PALETTE_PAIRS: ReadonlyArray<readonly [string, string]> = [
  ['--color-surface-0', '--surface-0'],
  ['--color-surface-1', '--surface-1'],
  ['--color-surface-2', '--surface-2'],
  ['--color-surface-3', '--surface-3'],
  ['--color-text-primary', '--text-1'],
  ['--color-text-secondary', '--text-2'],
  ['--color-text-tertiary', '--text-3'],
  ['--color-up', '--up'],
  ['--color-down', '--down'],
  ['--color-accent', '--accent'],
];

describe('repository invariants', () => {
  describe('Tauri / npm dependency pins and banned packages', () => {
    it('pins tauri-plugin-dialog, @tauri-apps/plugin-dialog, @tauri-apps/api, and tauri-plugin-global-shortcut', () => {
      const pkg = JSON.parse(readRepoFile('package.json')) as {
        dependencies?: Record<string, string>;
        devDependencies?: Record<string, string>;
      };
      const cargoToml = readRepoFile('src-tauri/Cargo.toml');

      expect(parseCargoDepVersion(cargoToml, 'tauri-plugin-dialog')).toBe('~2.7');
      expect(pkg.dependencies?.['@tauri-apps/plugin-dialog']).toMatch(/^~2\.7\.\d+$/);
      expect(pkg.dependencies?.['@tauri-apps/api']).toMatch(/^~2\.12\.\d+$/);
      expect(pkg.dependencies?.['@tauri-apps/plugin-opener']).toMatch(/^~2\.7\.\d+$/);
      expect(parseCargoDepVersion(cargoToml, 'tauri-plugin-global-shortcut')).toBe('~2.3');
    });

    it('forbids lucide-vue-next in package.json and src/ imports', () => {
      const pkg = JSON.parse(readRepoFile('package.json')) as {
        dependencies?: Record<string, string>;
        devDependencies?: Record<string, string>;
      };
      expect(pkg.dependencies?.['lucide-vue-next']).toBeUndefined();
      expect(pkg.devDependencies?.['lucide-vue-next']).toBeUndefined();

      const selfPath = path.resolve(__filename);
      const srcDir = path.join(REPO_ROOT, 'src');
      const files = walkFiles(
        srcDir,
        (f) => (f.endsWith('.ts') || f.endsWith('.vue')) && path.resolve(f) !== selfPath,
      );
      const offenders: string[] = [];
      for (const file of files) {
        const raw = fs.readFileSync(file, 'utf8');
        const code = stripJsComments(file.endsWith('.vue') ? extractScriptContent(raw) : raw);
        if (/\b(?:from|require\s*\(|import\s*\()\s*['"]lucide-vue-next(?:\/[^'"]*)?['"]/.test(code)) {
          offenders.push(path.relative(REPO_ROOT, file));
        }
      }
      expect(offenders).toEqual([]);
    });
  });

  describe('Tauri CSP, capabilities, and ticker width', () => {
    it('keeps connect-src IPC origins and ticker window properties in sync', () => {
      const conf = JSON.parse(readRepoFile('src-tauri/tauri.conf.json')) as {
        app: {
          security: { csp: string };
          windows: Array<{
            label: string;
            transparent?: boolean;
            resizable?: boolean;
            width?: number;
          }>;
        };
      };

      const directives = conf.app.security.csp
        .split(';')
        .map((d) => d.trim())
        .filter(Boolean);
      const connectSrc = directives.find((d) => d.startsWith('connect-src '));
      expect(connectSrc).toBeDefined();
      const tokens = connectSrc!.split(/\s+/).slice(1);
      expect(tokens).toContain("'self'");
      expect(tokens).toContain('ipc:');
      expect(tokens).toContain('http://ipc.localhost');

      const ticker = conf.app.windows.find((w) => w.label === 'ticker');
      expect(ticker).toBeDefined();
      expect(ticker!.transparent).toBe(true);
      expect(ticker!.resizable).toBe(false);

      const boundsMod = readRepoFile('src-tauri/src/window_bounds.rs');
      const widthMatch = /pub\s+const\s+TICKER_WIDTH\s*:\s*u32\s*=\s*(\d+)\s*;/.exec(boundsMod);
      expect(widthMatch).not.toBeNull();
      expect(ticker!.width).toBe(Number(widthMatch![1]));
    });

    it('never grants core:window:allow-set-size in capabilities', () => {
      const capDir = path.join(REPO_ROOT, 'src-tauri/capabilities');
      const capFiles = walkFiles(capDir, (f) => f.endsWith('.json'));
      expect(capFiles.length).toBeGreaterThan(0);

      for (const file of capFiles) {
        const cap = JSON.parse(fs.readFileSync(file, 'utf8')) as { permissions?: unknown };
        expect(
          hasCapabilityPermission(cap.permissions, 'core:window:allow-set-size'),
          `${path.relative(REPO_ROOT, file)} must not grant core:window:allow-set-size`,
        ).toBe(false);
      }
    });
  });

  describe('desktop entrypoint log bridge ordering', () => {
    it.each(['src/main.ts', 'src/ticker.ts', 'src/tickerDetail.ts'])(
      '%s imports ./bootstrapLog first',
      (entryPath) => {
        const raw = readRepoFile(entryPath);
        const withoutLeadingComments = raw.replace(/^(?:\s|\/\/[^\n]*|\/\*[\s\S]*?\*\/)*/, '');
        expect(withoutLeadingComments).toMatch(/^import\s+['"]\.\/bootstrapLog['"]\s*;/);
      },
    );
  });

  describe('first-paint lazy loading and klinecharts isolation', () => {
    it.each([
      ['src/components/watchlist/WatchlistTable.vue', 'StockDetail.vue'],
      ['src/components/index/IndexBar.vue', 'IndexDetail.vue'],
      ['src/components/layout/AppLayout.vue', 'SettingsPage.vue'],
    ])('%s lazy-loads %s via defineAsyncComponent without static import', (filePath, target) => {
      const code = stripJsComments(extractScriptContent(readRepoFile(filePath)));
      expect(hasStaticImportEndingWith(code, target)).toBe(false);
      expect(hasLazyDefineAsyncComponent(code, target)).toBe(true);
    });

    it('keeps klinecharts out of first-paint shell components', () => {
      const guardedFiles = [
        'src/App.vue',
        'src/components/layout/AppLayout.vue',
        'src/components/watchlist/WatchlistTable.vue',
        'src/components/index/IndexBar.vue',
        'src/components/ticker/TickerBar.vue',
      ];
      for (const filePath of guardedFiles) {
        const raw = readRepoFile(filePath);
        const code = stripJsComments(extractScriptContent(raw));
        const importsKline =
          /\b(?:import|export)\s+(?!\()[^;'"]*['"]klinecharts(?:\/[^'"]*)?['"]/.test(code) ||
          /\b(?:import|require)\s*\(\s*['"]klinecharts(?:\/[^'"]*)?['"]\s*\)/.test(code);
        expect(importsKline, `${filePath} must not import klinecharts`).toBe(false);
      }
    });
  });

  describe('CSS and UI component contracts', () => {
    it('keeps .chart-container height as 100% rather than a hardcoded px value', () => {
      const css = stripCssComments(readRepoFile('src/assets/chart.css'));
      const block = /\.chart-container\s*\{([^}]*)\}/.exec(css);
      expect(block).not.toBeNull();
      const heightMatch = /(?:^|[;\s])height\s*:\s*([^;]+)/i.exec(block![1]);
      expect(heightMatch).not.toBeNull();
      const heightVal = heightMatch![1].trim();
      expect(heightVal).not.toMatch(/px\b/i);
      expect(heightVal).toBe('100%');
    });

    it('orders US color-scheme overrides after light theme and defines all 8 tokens in both', () => {
      const css = stripCssComments(readRepoFile('src/assets/styles/variables.css'));
      const lightMatch = /^\[data-theme="light"\]\s*\{/m.exec(css);
      const usMatch = /^\[data-color-scheme="us"\]\s*\{([^}]*)\}/m.exec(css);
      const lightUsMatch = /^\[data-theme="light"\]\[data-color-scheme="us"\]\s*\{([^}]*)\}/m.exec(css);

      expect(lightMatch).not.toBeNull();
      expect(usMatch).not.toBeNull();
      expect(lightUsMatch).not.toBeNull();
      expect(usMatch!.index).toBeGreaterThan(lightMatch!.index);
      expect(lightUsMatch!.index).toBeGreaterThan(usMatch!.index);

      const requiredTokens = [
        '--color-up',
        '--color-up-bg',
        '--color-down',
        '--color-down-bg',
        '--color-up-bar',
        '--color-up-bar-end',
        '--color-down-bar',
        '--color-down-bar-end',
      ];
      for (const [label, body] of [
        ['[data-color-scheme="us"]', usMatch![1]],
        ['[data-theme="light"][data-color-scheme="us"]', lightUsMatch![1]],
      ] as const) {
        for (const token of requiredTokens) {
          expect(new RegExp(`${token}\\s*:`).test(body), `${label} must define ${token}`).toBe(true);
        }
      }
    });

    it('forbids native <select> elements in settings components', () => {
      const settingsDir = path.join(REPO_ROOT, 'src/components/settings');
      const vueFiles = walkFiles(settingsDir, (f) => f.endsWith('.vue'));
      expect(vueFiles.length).toBeGreaterThan(0);

      const offenders: string[] = [];
      for (const file of vueFiles) {
        const template = stripHtmlComments(extractTemplateContent(fs.readFileSync(file, 'utf8')));
        if (/<select(?:\s|>|\/)/i.test(template)) {
          offenders.push(path.relative(REPO_ROOT, file));
        }
      }
      expect(offenders).toEqual([]);
    });

    it('keeps table td rules free of color overrides that swallow .up/.down/.muted cell classes', () => {
      const srcDir = path.join(REPO_ROOT, 'src');
      const vueFiles = walkFiles(srcDir, (f) => f.endsWith('.vue'));
      const offenders: string[] = [];

      for (const file of vueFiles) {
        const raw = fs.readFileSync(file, 'utf8');
        const styleMatch = /<style\b[^>]*>([\s\S]*?)<\/style>/i.exec(raw);
        if (!styleMatch) continue;
        const css = stripCssComments(styleMatch[1]);
        for (const ruleMatch of css.matchAll(/([^{}@]+)\{([^{}]+)\}/g)) {
          const selectors = ruleMatch[1].split(',').map((s) => s.trim());
          const body = ruleMatch[2];
          if (!/(?:^|;|\s)color\s*:/.test(body)) continue;
          const bareTableTd = selectors.find((sel) => /\.[a-z0-9_-]+\s+td$/i.test(sel));
          if (bareTableTd) {
            offenders.push(`${path.relative(REPO_ROOT, file)}: ${bareTableTd}`);
          }
        }
      }

      expect(offenders).toEqual([]);
    });

    it('keeps sparkline rendering routed through a single source', () => {
      const previewCode = stripJsComments(
        extractScriptContent(readRepoFile('src/components/settings/SparklinePreview.vue')),
      );
      const tickerSparkCode = stripJsComments(
        extractScriptContent(readRepoFile('src/components/ticker/TickerSparkline.vue')),
      );
      const composableCode = stripJsComments(readRepoFile('src/composables/useTickerSparkline.ts'));

      expect(hasImportFrom(previewCode, '@/utils/tickerSparkline', 'paintTickerSparkline')).toBe(true);
      expect(hasImportFrom(tickerSparkCode, '@/composables/useTickerSparkline', 'useTickerSparkline')).toBe(true);
      expect(hasImportFrom(composableCode, '@/utils/tickerSparkline', 'paintTickerSparkline')).toBe(true);
    });
  });

  describe('packaging and cross-end website palette sync', () => {
    it('keeps screenshots out of public/', () => {
      const publicDir = path.join(REPO_ROOT, 'public');
      const screenshotDirFound: string[] = [];
      const badFiles: string[] = [];
      const screenshotNameRe = /^(main|market|detail|index|ticker|add-stock)-.*\.(png|jpg|jpeg)$/i;

      function scan(dir: string) {
        for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
          const full = path.join(dir, entry.name);
          if (entry.isDirectory()) {
            if (entry.name.toLowerCase() === 'screenshots') {
              screenshotDirFound.push(path.relative(REPO_ROOT, full));
            }
            scan(full);
          } else if (/\.webp$/i.test(entry.name) || screenshotNameRe.test(entry.name)) {
            badFiles.push(path.relative(REPO_ROOT, full));
          }
        }
      }

      scan(publicDir);
      expect(screenshotDirFound).toEqual([]);
      expect(badFiles).toEqual([]);
    });

    it('keeps all 10 shared palette tokens identical in dark and light themes across app and website', () => {
      const appCss = stripCssComments(readRepoFile('src/assets/styles/variables.css'));
      const webCss = stripCssComments(readRepoFile('website/styles.css'));

      const appDark = parseCssBlockVars(appCss, /^:root\s*\{([^}]*)\}/m);
      const webDark = parseCssBlockVars(webCss, /^:root\s*\{([^}]*)\}/m);
      const appLight = parseCssBlockVars(appCss, /^\[data-theme="light"\]\s*\{([^}]*)\}/m);
      const webLight = parseCssBlockVars(webCss, /^\[data-theme="light"\]\s*\{([^}]*)\}/m);

      for (const [theme, appVars, webVars] of [
        ['dark (:root)', appDark, webDark],
        ['light ([data-theme="light"])', appLight, webLight],
      ] as const) {
        for (const [appToken, webToken] of SHARED_PALETTE_PAIRS) {
          expect(appVars[appToken], `missing ${appToken} in app ${theme}`).toBeDefined();
          expect(webVars[webToken], `missing ${webToken} in website ${theme}`).toBeDefined();
          expect(
            webVars[webToken],
            `${theme}: website ${webToken} must match app ${appToken}`,
          ).toBe(appVars[appToken]);
        }
      }
    });
  });
});
