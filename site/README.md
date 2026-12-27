# Website for Slipway

The public website: features, prices, comparisons, blog, forms. An app of its own, built with
[Astro](https://astro.build) into plain files that any web host can deliver. The product itself is in
`web/` and `server/`.

Needs Node.js 22.23 or newer. From this folder:

```sh
npm install
npm run dev      # http://localhost:4400, changes show at once
npm run build    # writes dist/
npm run check    # after a build: dead links, missing texts, and what is still open
```

Settings are in `.env`; [`.env.example`](.env.example) explains each one.

**To publish,** give the content of `dist/` to a host such as Cloudflare Pages, Netlify or your own
web server. Folder `site`, build command `npm run build`. The host should answer `/pricing` with
`pricing.html`, and show `404.html` for unknown addresses. Both services do so by themselves. For
Caddy: `try_files {path} {path}.html`.

[MARKETING.md](MARKETING.md) is for the people who write and advertise.
