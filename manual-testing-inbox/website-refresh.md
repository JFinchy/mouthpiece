# Website brought up to date with the app

Branch: `site-refresh`
Files changed: `site/` (four pages, `roadmap.js`, `main.js`, `styles.css`, three images in `site/media/`)

## What to verify

The site now describes the app as of 0.9.1. Links, anchors, images and width
were checked by script; whether the words are right, and how you want the
product pitched, needs a person.

## Steps

1. `python3 -I -m http.server 8000 -d site`, then open <http://localhost:8000>.
2. Read the home, features, guides and roadmap pages, on a laptop and a phone width.
3. Follow one guide (clipboard or prompter) in the real app and check the button names match.
4. On the roadmap, click a few items and the status filters.

## Pass criteria

Nothing on the pages contradicts what the app does, and every guide step can be
followed as written.
