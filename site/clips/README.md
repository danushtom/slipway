# The clips on the website

Short films of the real app in use. `scenes.mjs` says what happens in each, and `studio.mjs` records
it and draws the pointer, the clicks and the zooms. Film them again when the app looks different.

You need `ffmpeg`, Chrome or Edge, and a Slipway with made-up data. In PowerShell, from the top folder:

```powershell
$env:SLIPWAY_DB = "slipway_clips"; cargo run    # a database of its own, never the real one
node scripts/seed-demo.mjs; node scripts/seed-docs.mjs; node scripts/seed-code.mjs   # second terminal
cd site; node clips/sample.mjs
npm run clips                  # all of them, or: npm run clips -- board review
```

The clip `notes` shows what AI finds. For that, run `node clips/pretend.mjs`, a stand-in for Claude that answers what
`answers.mjs` holds, and start Slipway with `SLIPWAY_AI_KEY=example` and `SLIPWAY_AI_URL=http://127.0.0.1:4199` too.

The clip `pipeline` also needs a run to look at: connect a runner, and start the pipeline once.
Each scene changes the data a little. For a second take, start again with a new database name.

The films end up in `public/clips`, each with its first picture beside it.
