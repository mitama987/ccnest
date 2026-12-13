// Fake claude for emoji-input.py: raw-mode stdin, every chunk goes to <EMOJI_LOG> as hex.
const fs = require('fs');
const log = process.env.EMOJI_LOG;
const w = (s) => fs.appendFileSync(log, s + '\n');
w('START');
process.stdout.write('stub ready\r\n> ');
process.stdin.setRawMode(true);
process.stdin.on('data', (d) => {
  w('DATA ' + d.toString('hex'));
  process.stdout.write(d.toString('utf8').replace(/\r/g, '\r\n> ').replace(/\x1b/g, '^['));
});
setInterval(() => {}, 1000);
