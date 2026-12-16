import {readFileSync, readdirSync} from 'node:fs';
const [a, b] = process.argv.slice(2);
for (const f of readdirSync(a).filter(f => f.endsWith('.out'))) {
  const x = JSON.stringify(JSON.parse(readFileSync(`${a}/${f}`)).snapshot), y = JSON.stringify(JSON.parse(readFileSync(`${b}/${f}`)).snapshot);
  console.log(x === y ? 'same' : 'DIFF', f);
}
