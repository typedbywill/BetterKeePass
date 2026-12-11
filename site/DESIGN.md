# Landing page design guide

Audience: people who already use KeePass or KeePassXC. Job of the page: get them to download the beta and try it on a copy of their vault.

## Concept: the page is laid out like an open vault
On wide screens (>= 1024px) a sticky left sidebar holds the section links drawn as a KeePass group tree: root node "BetterKeePass", children indented with a thin vertical guide, folder-like inline SVG icons, current section highlighted the way the app highlights a selected group. Content sits to the right, left-aligned. Below 1024px the tree becomes a compact top bar with a `<details>` menu that works without JS.
The tree is the one bold idea. Everything around it stays quiet.

## Tokens
Copy the values of `:root` and `.dark` from `apps/desktop/src/index.css` (default theme only). Follow `prefers-color-scheme`; no theme toggle for the page itself.
Fonts: Geist Variable for everything, self-hosted through @fontsource-variable/geist. Geist Mono only for commands and file names.
Scale (px): 15, 17, 20, 28, 40, hero clamp(40, 5.5vw, 72). Headline weight 600, letter-spacing -0.03em, line-height 1.05, text-wrap: balance. Body 17/1.6, max 64ch.
Spacing steps: 4 8 12 16 24 40 64 112. Radius: 6px controls, 10px screenshots, nothing else rounded.

## Layout
- Hero: headline, lead, actions, version line, then a large screenshot that runs to the right edge of the viewport.
- Sections differ in structure according to content. Never a grid of identical cards.
- Sync: text beside a figure built in HTML/CSS/SVG: two small vault lists (laptop, phone) joined by lines into a merged list. On mobile they stack.

## Do not use
All-caps labels, eyebrow text above headings, gradient washes, drop-shadowed card grids, numbered markers, a coloured word inside a headline, arrows appended to links, middle dots joining text, padlock or shield illustrations (the app logo is fine), fade-in on scroll, emoji.

## Quality floor
WCAG AA contrast, visible focus ring, reduced motion respected, no horizontal scroll at 360px, usable without JS, no third-party requests in the browser.
