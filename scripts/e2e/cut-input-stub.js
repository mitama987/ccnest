// Fake Claude Code input box for cut-selection.py (v0.1.76).
// Draws a conversation line, the input box between two rules (U+276F + NBSP + text) and puts the
// terminal cursor on the input caret, like Claude Code does. Keys it understands:
//   ESC[D / ESC OD  caret left      ESC[C / ESC OC  caret right
//   0x7f / 0x08     Backspace       ESC[3~          Delete
//   0x15            clear the input (test reset)    ESC[200~ ... ESC[201~  paste
//   printable       insert at the caret
// While the file <CUT_STUCK_FILE> exists the caret ignores the arrows (a Claude whose caret
// does not move). Every chunk read goes to <CUT_LOG> as "DATA <hex>", every state as
// "TEXT <hex of the text> CARET <n>".
const fs = require('fs');
const log = process.env.CUT_LOG;
const stuckFile = process.env.CUT_STUCK_FILE || '';
const w = (s) => fs.appendFileSync(log, s + '\n');
let text = [];
let caret = 0;
const width = (ch) => (ch.codePointAt(0) >= 0x1100 ? 2 : 1);
const stuck = () => stuckFile !== '' && fs.existsSync(stuckFile);

function render() {
  const col = 2 + text.slice(0, caret).reduce((a, c) => a + width(c), 0);
  let out = '\x1b[?2026h\x1b[?25l';
  out += '\x1b[1;1H\x1b[2K\u25cf reply line \u276f not the input';
  out += '\x1b[3;1H\x1b[2K' + '\u2500'.repeat(60);
  out += '\x1b[4;1H\x1b[2K\u276f\u00a0' + text.join('');
  out += '\x1b[5;1H\x1b[2K' + '\u2500'.repeat(60);
  out += '\x1b[6;1H\x1b[2K  ? for shortcuts';
  out += `\x1b[4;${col + 1}H\x1b[?25h\x1b[?2026l`;
  process.stdout.write(out);
  w('TEXT ' + Buffer.from(text.join(''), 'utf8').toString('hex') + ' CARET ' + caret);
}

function insert(s) {
  for (const ch of s) {
    text.splice(caret, 0, ch);
    caret += 1;
  }
}

function feed(s) {
  let i = 0;
  while (i < s.length) {
    const rest = s.slice(i);
    if (rest.startsWith('\x1b[200~')) {
      const end = rest.indexOf('\x1b[201~');
      const body = end < 0 ? rest.slice(6) : rest.slice(6, end);
      insert(body.replace(/\r/g, ' '));
      i += end < 0 ? rest.length : end + 6;
    } else if (rest.startsWith('\x1b[D') || rest.startsWith('\x1bOD')) {
      if (!stuck()) caret = Math.max(0, caret - 1);
      i += 3;
    } else if (rest.startsWith('\x1b[C') || rest.startsWith('\x1bOC')) {
      if (!stuck()) caret = Math.min(text.length, caret + 1);
      i += 3;
    } else if (rest.startsWith('\x1b[3~')) {
      text.splice(caret, 1);
      i += 4;
    } else if (rest[0] === '\x1b') {
      i += 2; // other escapes: not used by the test
    } else if (rest[0] === '\x7f' || rest[0] === '\x08') {
      if (caret > 0) {
        text.splice(caret - 1, 1);
        caret -= 1;
      }
      i += 1;
    } else if (rest[0] === '\x15' || rest[0] === '\x03') {
      text = [];
      caret = 0;
      i += 1;
    } else if (rest.codePointAt(0) >= 0x20) {
      const ch = String.fromCodePoint(rest.codePointAt(0));
      insert(ch);
      i += ch.length;
    } else {
      i += 1;
    }
  }
}

w('START');
process.stdout.write('\x1b[2J');
render();
process.stdin.setRawMode(true);
process.stdin.on('data', (d) => {
  w('DATA ' + d.toString('hex'));
  feed(d.toString('utf8'));
  render();
});
setInterval(() => {}, 1000);
