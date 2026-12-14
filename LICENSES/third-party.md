# Third-party material in the web panel

- Font Awesome Free 6.5.2 (solid icons): icons CC BY 4.0, https://fontawesome.com/license/free. Path data is vendored in `crates/pes-server/src/web/icons.rs` and drawn as inline SVG. Copyright Fonticons, Inc.
- flag-icons (country flags, SVG): MIT License, Copyright (c) 2013 Panayiotis Lipiridis. Files are vendored in `crates/pes-server/assets/flags/` and served at `/static/flags/<cc>.svg`.
- Quick Express (brand font, by Gray Graphics): loaded from CDNFonts' stylesheet (`[web] brand_font_css`). The author's readme calls it freeware. Not redistributed by this project. The credit is an HTML comment in every page head (`[web] brand_font_credit` overrides its text) and is listed on `/credits`. The author's own terms for web use are unverified.
- The same three credits are listed on the public `/credits` page.
