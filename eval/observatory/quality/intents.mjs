// Usage: node intents.mjs LIB_JS < lines ; prints the page's small-talk intent (or "-") per line.
const lib = await import(process.argv[2]);
const lines = (await new Promise(r => { let d = ''; process.stdin.on('data', c => d += c); process.stdin.on('end', () => r(d)); })).split('\n').filter(Boolean);
for (const l of lines) console.log(lib.smallTalkIntent(l) || '-');
