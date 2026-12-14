# Project site

A static site for GitHub Pages, generated from the repository's own Markdown: `README.md`
(overview and screenshots), `STATUS.md`, `CONTRIBUTING.md` and every file in `docs/`. Nothing in
it is written twice; edit the Markdown and rebuild.

Build it locally from the repository root:

    npm install --no-save marked@12.0.2 @fortawesome/fontawesome-free@6.5.2
    SITE_COPY_IMG=1 node site/build.mjs site/dist

then open `site/dist/index.html`. `SITE_COPY_IMG=1` copies `img/` next to the output, where the
pages' image links point.

Relative links between Markdown files become links between pages. A link to anything else in the
repository, such as source code, points at the file on GitHub. Heading anchors follow GitHub's
rules, so links written for GitHub keep working.

`build.mjs` is the generator, `style.css` the only stylesheet (light and dark, readable on a
phone). The `Pages` workflow in `.github/workflows/pages.yml` builds and deploys it on every push
to `main` that touches the site or the Markdown; set Pages > Source to "GitHub Actions" once in the
repository settings.
