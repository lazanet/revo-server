// Builds the static site from README.md, STATUS.md, CONTRIBUTING.md and docs/*.md.
//
//   npm install --no-save marked@12.0.2 && node site/build.mjs [outdir]
//
// Run from the repository root. Output defaults to site/dist. The deploy
// workflow also copies img/ next to the output, which is where the pages'
// image links point.
import { readFileSync, writeFileSync, mkdirSync, readdirSync, existsSync, statSync, copyFileSync, cpSync } from 'node:fs';
import { dirname, join, posix } from 'node:path';
import { marked } from 'marked';
import { createHash } from 'node:crypto';

const REPO = 'lazanet/revo-server';
const BLOB = `https://github.com/${REPO}/blob/main/`;
const TREE = `https://github.com/${REPO}/tree/main/`;
const RAW = `https://raw.githubusercontent.com/${REPO}/main/`;
const out = process.argv[2] || 'site/dist';
// A query string on the stylesheet link makes browsers fetch a changed file instead of a cached one.
const cssVer = createHash('md5').update(readFileSync('site/style.css')).digest('hex').slice(0, 8);
const read = (p) => readFileSync(p, 'utf8');
const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

const slug = (raw) =>
  raw.toLowerCase().replace(/<[^>]*>/g, '').replace(/&[a-z#0-9]+;/g, '')
    .replace(/[^\p{L}\p{N}\s_-]/gu, '').trim().replace(/\s/g, '-');

function render(md) {
  const seen = new Map();
  const renderer = new marked.Renderer();
  renderer.heading = (text, level, raw) => {
    let id = slug(raw);
    const n = seen.get(id) || 0;
    seen.set(id, n + 1);
    if (n) id += `-${n}`;
    return `<h${level} id="${id}"><a class="anchor" href="#${id}">#</a>${text}</h${level}>\n`;
  };
  renderer.table = (head, body) => `<div class="table-wrap"><table><thead>${head}</thead><tbody>${body}</tbody></table></div>\n`;
  return marked.parse(md, { renderer, gfm: true, mangle: false, headerIds: false });
}

// ---- sources -------------------------------------------------------------
const pages = []; // { src, out, title, html, kind }
const titleOf = (md, fallback) => (md.match(/^#\s+(.+)$/m) || [, fallback])[1].replace(/[`*_]/g, '');

const readme = read('README.md');
const parts = readme.split(/\n(?=## )/);
const head = parts.shift().replace(/<p align="center">[\s\S]*?<\/p>\s*/g, '').replace(/<h1[\s\S]*?<\/h1>\s*/g, '').trim();
const section = (name) => parts.find((p) => p.startsWith(`## ${name}`)) || '';
const sectionBody = (name) => section(name).replace(/^## [^\n]*\n/, '').trim();

// Titles of the screenshots section, each with its hero image.
const titles = [...section('Screenshots').matchAll(/<summary><b>([^<]+)<\/b><\/summary>\s*\n\s*!\[([^\]]*)\]\(([^)]+)\)/g)]
  .map(([, name, alt, img]) => ({ name, alt, img, id: slug(name) }));

// The screenshots page: every title open, with a jump list on top.
const shotsMd = section('Screenshots')
  .replace(/^## Screenshots/, '# Screenshots')
  .replace(/Expand a title for its hero shot and the step-by-step\s+screens\./, 'Each title has its hero shot and the step-by-step screens.')
  .replace(/<details>\s*\n<summary><b>([^<]+)<\/b><\/summary>/g, (m, name) => `<details open class="title" id="${slug(name)}">\n<summary><b>${name}</b></summary>`)
  .replace(/<details>/g, '<details class="steps">');
const jump = `<p class="chips">${titles.map((t) => `<a href="#${t.id}">${esc(t.name)}</a>`).join('')}</p>`;

// Short copy for the home page; the guides hold the detail.
const features = [
  ['One server, many games', 'Every PES that went online runs side by side in one small process.'],
  ['Web panel', 'Sign-up, linking your game, the files each player downloads, and admin tools.'],
  ['Lobbies and matches', 'Rooms, quick match, rankings, friends and mail, where the game has them.'],
  ['Play behind NAT', 'An optional relay carries match traffic for players who cannot forward ports.'],
  ['myClub and Master League', 'Club, squad and transfer handling for the titles that have them.'],
  ['Small and steady', 'A 500-player lobby held about 39 MB in a load test, and state survives restarts.'],
].map(([title, body]) => ({ title, body }));
const steps = {
  play: ['Register on the server\'s web panel.', 'Link your game: your Steam id, or a CD key for the older titles.', 'Download your game\'s files, a small zip, and unpack it next to the game.', 'Start the game and go online.'],
  host: ['Download a release for Linux or Windows, or build from source.', 'In <code>revoserver.toml</code>, set <code>advertise_ip</code> and the titles you serve.', 'Create the first admin and start <code>revoserver</code>.', 'Open the panel, where your players register.'],
};

// Supported games: the table and its legend only.
const games = section('Supported games');
const gamesMd = games.slice(0, games.indexOf('\n', games.indexOf('<sub>'))).trim();
const demote = (md) => md.replace(/^## /, '# ');

pages.push({ src: 'README.md', out: 'index.html', title: 'RevoServer', md: gamesMd, kind: 'home', titles, features, steps });
pages.push({ src: 'README.md#player-quick-start', out: 'play.html', title: 'Player guide', md: demote(section('Player quick start')).replace('# Player quick start', '# Player guide'), kind: 'page' });
pages.push({ src: 'README.md#server-quick-start', out: 'host.html', title: 'Run a server', md: demote(section('Server quick start')).replace('# Server quick start', '# Run a server'), kind: 'page' });
pages.push({ src: 'README.md#license', out: 'license.html', title: 'License', md: demote(section('License')), kind: 'page' });
pages.push({ src: 'README.md#screenshots', out: 'screenshots.html', title: 'Screenshots', md: shotsMd, kind: 'page', jump });
pages.push({ src: 'STATUS.md', out: 'status.html', title: 'Status', md: read('STATUS.md'), kind: 'page' });
pages.push({ src: 'CONTRIBUTING.md', out: 'contributing.html', title: 'Contributing', md: read('CONTRIBUTING.md'), kind: 'page' });
const docs = readdirSync('docs').filter((f) => f.endsWith('.md')).sort();
for (const f of docs) {
  const md = read(`docs/${f}`);
  pages.push({ src: `docs/${f}`, out: `docs/${f.replace(/\.md$/, '.html')}`, title: titleOf(md, f), md, kind: 'doc' });
}

const outOf = new Map(pages.filter((p) => !p.src.includes('#')).map((p) => [p.src, p.out]));
outOf.set('docs/README.md', 'docs/index.html');
outOf.set('docs', 'docs/index.html');
outOf.set('docs/', 'docs/index.html');

// ---- link rewriting ------------------------------------------------------
function relTo(from, to) {
  return posix.relative(posix.dirname(from), to) || posix.basename(to);
}
function rewrite(html, page) {
  const srcDir = posix.dirname(page.src.replace(/#.*/, ''));
  return html.replace(/\b(href|src)="([^"]*)"/g, (m, attr, val) => {
    if (!val || /^(https?:|mailto:|data:|#)/.test(val)) return m;
    const [pathPart, hash = ''] = val.split('#');
    const target = posix.normalize(posix.join(srcDir === '.' ? '' : srcDir, pathPart)).replace(/\/$/, '');
    if (target.startsWith('..')) return m;
    const h = hash ? `#${hash}` : '';
    if (outOf.has(target)) return `${attr}="${relTo(page.out, outOf.get(target))}${h}"`;
    if (target === 'README.md') return `${attr}="${relTo(page.out, 'index.html')}${h}"`;
    if (target.startsWith('img/')) return `${attr}="${relTo(page.out, target)}${h}"`;
    if (existsSync(target)) {
      const dir = statSync(target).isDirectory();
      if (attr === 'src') return `src="${RAW}${target}"`;
      return `href="${(dir ? TREE : BLOB) + target}${h}"`;
    }
    return m;
  });
}

// ---- template ------------------------------------------------------------
const nav = [
  ['index.html', 'Overview', 'house'],
  ['play.html', 'Play', 'gamepad'],
  ['host.html', 'Host', 'server'],
  ['docs/admin.html', 'Admin', 'user-shield'],
  ['docs/titles.html', 'Games', 'futbol'],
  ['screenshots.html', 'Screenshots', 'images'],
  ['status.html', 'Status', 'clipboard-check'],
  ['docs/index.html', 'Docs', 'book'],
];
const featureIcons = ['server', 'user-gear', 'trophy', 'tower-broadcast', 'people-group', 'bolt'];
const badges = [['scale-balanced', 'AGPL-3.0-or-later'], ['gear', 'Written in Rust'], ['desktop', 'Linux and Windows'], ['futbol', 'PES 4 to PES 2021']];
const ico = (n, brand = false) => `<i class="fa-${brand ? 'brands' : 'solid'} fa-${n}" aria-hidden="true"></i>`;
const brandName = '<span class="brandname">RevoServer</span>';

function shell(page, body, description) {
  const up = posix.dirname(page.out) === '.' ? '' : '../';
  const links = nav.map(([h, t, ic]) => `<a href="${up}${h}"${h === page.out ? ' aria-current="page"' : ''}>${ico(ic)}${t}</a>`).join('');
  const hero = page.kind === 'home' ? `
<div class="hero-bleed"><section class="hero">
  <div class="hero-text">
    <img class="mark" src="${up}img/logo.svg" alt="" width="64" height="64">
    <h1><span class="brandname">RevoServer</span></h1>
    <p class="lead">Play Pro Evolution Soccer and Winning Eleven online again.</p>
    <p>An open-source lobby server for the retired Konami services, in Rust: one fast, lean process for every PES that ever went online.</p>
    <ul class="badges">${badges.map(([i, t]) => `<li>${ico(i)}${t}</li>`).join('')}</ul>
    <p class="cta"><a class="btn" href="play.html">${ico('gamepad')}Player guide</a><a class="btn alt" href="host.html">${ico('server')}Run a server</a><a class="btn alt" href="screenshots.html">${ico('images')}Screenshots</a><a class="btn alt" href="https://github.com/${REPO}">${ico('github', true)}Source</a></p>
  </div>
  <figure class="hero-shot"><img src="${up}img/pes2013.jpg" alt="Two PES 2013 clients in the same online match through RevoServer"><figcaption>Two retail PES 2013 clients in one online match through this server.</figcaption></figure>
</section></div>` : '';
  const sections = page.kind === 'home' ? `
<section class="band reveal" id="showcase">
  <h2>${ico('images')}Every title, in a real match</h2>
  <p class="sub">Each shot is two retail clients in the same online match through this server.</p>
  <div class="gallery">${page.titles.map((t) => `<a class="shot" href="screenshots.html#${t.id}"><img loading="lazy" src="${up}${t.img}" alt="${esc(t.alt)}"><span>${esc(t.name)}</span></a>`).join('')}</div>
  <p class="more"><a class="btn alt" href="screenshots.html">${ico('images')}All screenshots, step by step</a></p>
</section>
<section class="band reveal" id="basics">
  <h2>${ico('flag-checkered')}The basics</h2>
  <div class="two">
    <div class="card"><h3>${ico('gamepad')}Playing</h3><ol class="steps">${page.steps.play.map((x) => `<li>${x}</li>`).join('')}</ol><a class="go" href="play.html">Player guide ${ico('arrow-right')}</a></div>
    <div class="card"><h3>${ico('server')}Running a server</h3><ol class="steps">${page.steps.host.map((x) => `<li>${x}</li>`).join('')}</ol><a class="go" href="host.html">Server guide ${ico('arrow-right')}</a></div>
  </div>
</section>
<section class="band reveal" id="what-it-does">
  <h2>${ico('wand-magic-sparkles')}What it does</h2>
  <div class="cards">${page.features.map((f, i) => `<div class="card"><span class="ico">${ico(featureIcons[i % featureIcons.length])}</span><h3>${f.title}</h3><p>${f.body}</p></div>`).join('')}</div>
</section>` : '';
  // Contents list for long pages.
  let toc = '';
  const heads = [...body.matchAll(/<h([23]) id="([^"]+)"><a class="anchor"[^>]*>#<\/a>([\s\S]*?)<\/h\1>/g)];
  const h2n = heads.filter((h) => h[1] === '2').length;
  if (page.kind !== 'home' && !page.jump && h2n >= 3) {
    toc = `<aside class="toc"><h4>On this page</h4>${heads.slice(0, 60).map(([, l, id, t]) => `<a class="l${l}" href="#${id}">${t.replace(/<[^>]+>/g, '')}</a>`).join('')}</aside>`;
  }
  const crumb = page.kind === 'doc' && page.out !== 'docs/index.html' ? `<div class="pagehead"><div class="crumb"><a href="${up}index.html">Home</a> / <a href="${up}docs/index.html">Docs</a> / ${esc(page.title)}</div></div>` : '';
  const title = page.kind === 'home' ? 'RevoServer - online PES and Winning Eleven' : `${esc(page.title)} - RevoServer`;
  const gh = `https://github.com/${REPO}`;
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title}</title>
<meta name="description" content="${esc(description)}">
<link rel="icon" href="${up}favicon.svg" type="image/svg+xml">
<link href="https://fonts.cdnfonts.com/css/quickexpress" rel="stylesheet">
<link rel="stylesheet" href="${up}vendor/fontawesome/css/all.min.css">
<link rel="stylesheet" href="${up}style.css?v=${cssVer}">
</head>
<body>
<header class="top"><div class="bar">
  <a class="brand" href="${up}index.html"><img src="${up}img/logo.svg" alt="" width="28" height="28">${brandName}</a>
  <nav>${links}</nav>
  <a class="gh" href="${gh}">${ico('github', true)}<span>GitHub</span></a>
</div></header>
${hero}
${crumb}
<main>${sections}
${page.kind === 'home' ? `<div class="layout no-toc reveal"><article class="home">${body}</article></div>` : `<div class="layout${toc ? '' : ' no-toc'}"><article class="${page.kind}">${body}</article>${toc}</div>`}
</main>
<footer>
  <div class="fcols">
    <div><div class="fb"><img src="${up}img/logo.svg" alt="" width="26" height="26">${brandName}</div><p>An open-source server for the online modes of Pro Evolution Soccer and Winning Eleven.</p></div>
    <div><h5>Use it</h5><a href="${up}play.html">Player guide</a><a href="${up}host.html">Run a server</a><a href="${up}docs/admin.html">Admin guide</a><a href="${up}docs/titles.html">Games</a></div>
    <div><h5>Learn more</h5><a href="${up}screenshots.html">Screenshots</a><a href="${up}status.html">Status</a><a href="${up}docs/index.html">All docs</a><a href="${up}contributing.html">Contributing</a></div>
    <div><h5>Project</h5><a href="${gh}">${ico('github', true)} Source code</a><a href="${gh}/issues">${ico('bug')} Issues</a><a href="${up}license.html">${ico('scale-balanced')} License</a></div>
  </div>
  <div class="legal">
    <p>Copyright &copy; 2026 lazanet / PLAY-Serbia. Licensed under the <a href="https://www.gnu.org/licenses/agpl-3.0.html">GNU AGPL v3 or later</a>.</p>
    <p>Not affiliated with Konami. The games and their trademarks belong to their owners. Icons by <a href="https://fontawesome.com">Font Awesome</a> (CC BY 4.0). Brand font: Quick Express by Gray Graphics.${page.kind === 'doc' || page.kind === 'page' ? ` <a href="${BLOB}${page.src.replace(/#.*/, '')}">View this page on GitHub</a>.` : ''}</p>
  </div>
</footer>
<script>
(function () {
  var io = 'IntersectionObserver' in window ? new IntersectionObserver(function (es) { es.forEach(function (e) { if (e.isIntersecting) { e.target.classList.add('in'); io.unobserve(e.target); } }); }, { threshold: .08 }) : null;
  document.querySelectorAll('.reveal').forEach(function (el) { if (io) io.observe(el); else el.classList.add('in'); });
  // Image viewer: a click on a content image opens it at full size in a modal.
  var imgs = Array.prototype.slice.call(document.querySelectorAll('article img, .hero-shot img')).filter(function (i) { return !i.closest('a'); });
  if (imgs.length) {
    var lb = document.createElement('div');
    lb.className = 'lb'; lb.setAttribute('role', 'dialog'); lb.setAttribute('aria-modal', 'true'); lb.setAttribute('aria-label', 'Image viewer'); lb.hidden = true;
    lb.innerHTML = '<button class="lb-close" type="button" aria-label="Close">&times;</button><button class="lb-nav lb-prev" type="button" aria-label="Previous image">&#8249;</button><figure class="lb-fig"><img alt=""><figcaption></figcaption></figure><button class="lb-nav lb-next" type="button" aria-label="Next image">&#8250;</button>';
    document.body.appendChild(lb);
    var big = lb.querySelector('img'), cap = lb.querySelector('figcaption'), cur = -1, opener = null;
    var show = function (n) {
      cur = (n + imgs.length) % imgs.length;
      var el = imgs[cur], fig = el.closest('figure'), c = fig && fig.querySelector('figcaption');
      big.src = el.currentSrc || el.src; big.alt = el.alt || '';
      cap.textContent = (c ? c.textContent : el.alt) || '';
      lb.classList.toggle('single', imgs.length < 2);
    };
    var open = function (n) { opener = document.activeElement; show(n); lb.hidden = false; document.body.classList.add('lb-open'); lb.querySelector('.lb-close').focus(); };
    var close = function () { lb.hidden = true; big.removeAttribute('src'); document.body.classList.remove('lb-open'); if (opener && opener.focus) opener.focus(); };
    imgs.forEach(function (el, n) {
      el.classList.add('zoomable'); el.tabIndex = 0; el.setAttribute('role', 'button');
      el.addEventListener('click', function () { open(n); });
      el.addEventListener('keydown', function (e) { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open(n); } });
    });
    lb.addEventListener('click', function (e) {
      if (e.target.closest('.lb-prev')) show(cur - 1);
      else if (e.target.closest('.lb-next')) show(cur + 1);
      else if (e.target === big) return;
      else close();
    });
    document.addEventListener('keydown', function (e) {
      if (lb.hidden) return;
      if (e.key === 'Escape') close();
      else if (e.key === 'ArrowLeft') show(cur - 1);
      else if (e.key === 'ArrowRight') show(cur + 1);
      else if (e.key === 'Tab') { e.preventDefault(); lb.querySelector('.lb-close').focus(); }
    });
  }
  document.querySelectorAll('pre').forEach(function (pre) {
    var b = document.createElement('button'); b.className = 'copy'; b.type = 'button'; b.textContent = 'Copy';
    b.onclick = function () { var t = pre.querySelector('code') ? pre.querySelector('code').innerText : pre.innerText; (navigator.clipboard ? navigator.clipboard.writeText(t) : Promise.reject()).then(function () { b.textContent = 'Copied'; setTimeout(function () { b.textContent = 'Copy'; }, 1500); }, function () {}); };
    pre.appendChild(b);
  });
})();
</script>
</body>
</html>
`;
}

// ---- docs index ----------------------------------------------------------
const docList = pages.filter((p) => p.kind === 'doc');
const indexMd = `# Documentation

The pages below are the repository's own notes, rendered as they are written. Start with the
[setup guide](setup.md) and the [admin guide](admin.md); the per-title notes are in
[games](titles.md). The rest are protocol write-ups, each saying what was observed from a real
client and what is inferred.

${docList.map((p) => `- [${p.title}](${p.src.replace(/^docs\//, '')})`).join('\n')}
`;
pages.push({ src: 'docs/README.md', out: 'docs/index.html', title: 'Documentation', md: indexMd, kind: 'doc' });

// ---- write ---------------------------------------------------------------
for (const p of pages) {
  let html = render(p.md);
  if (p.jump) {
    // Step tables (image | caption) become a grid of figures.
    html = html.replace(/<div class="table-wrap"><table>[\s\S]*?<\/table><\/div>/g, (tbl) => {
      const rows = [...tbl.matchAll(/<tr>\s*<td[^>]*>([\s\S]*?)<\/td>\s*<td[^>]*>([\s\S]*?)<\/td>\s*<\/tr>/g)];
      if (!rows.length) return tbl;
      return `<div class="steps-grid">${rows.map(([, img, cap]) => `<figure>${img.trim()}<figcaption>${cap.trim()}</figcaption></figure>`).join('')}</div>`;
    });
  }
  if (p.jump) html = html.replace('</h1>', `</h1>${p.jump}`);
  html = rewrite(html, p).replace(/<img /g, '<img loading="lazy" ');
  const first = (p.md.match(/^[A-Za-z][^\n]{40,}/m) || [''])[0].replace(/[*_`\[\]]/g, '').slice(0, 200);
  const file = join(out, p.out);
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, shell(p, html, first || 'An open-source server for the online modes of Pro Evolution Soccer and Winning Eleven.'));
}
copyFileSync('site/style.css', join(out, 'style.css'));
copyFileSync('site/favicon.svg', join(out, 'favicon.svg'));
const fa = 'node_modules/@fortawesome/fontawesome-free';
if (existsSync(fa)) {
  mkdirSync(join(out, 'vendor/fontawesome/css'), { recursive: true });
  mkdirSync(join(out, 'vendor/fontawesome/webfonts'), { recursive: true });
  copyFileSync(`${fa}/css/all.min.css`, join(out, 'vendor/fontawesome/css/all.min.css'));
  copyFileSync(`${fa}/LICENSE.txt`, join(out, 'vendor/fontawesome/LICENSE.txt'));
  for (const f of ['fa-solid-900.woff2', 'fa-brands-400.woff2', 'fa-regular-400.woff2']) copyFileSync(`${fa}/webfonts/${f}`, join(out, 'vendor/fontawesome/webfonts', f));
} else console.warn('site: @fortawesome/fontawesome-free is not installed, icons will be missing');
writeFileSync(join(out, '.nojekyll'), '');
if (existsSync('img') && process.env.SITE_COPY_IMG === '1') cpSync('img', join(out, 'img'), { recursive: true });
console.log(`site: ${pages.length} pages in ${out}`);
