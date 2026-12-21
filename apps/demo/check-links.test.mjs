// The extraction of external links (check-links.mjs), without a network: what a page's HTML and the tour name.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {extractLinks, tourLinks, checkAll} from './check-links.mjs';

test('external links come from href and src, once each, fragments cut, in order of first use', () => {
  const html = `<a href="https://example.org/a#x">a</a> <a href='https://example.org/a#y'>again</a>
    <img src="https://example.org/i.png"> <a href="http://example.net/">plain</a>
    <a href="notices.html">own</a> <a href="#top">fragment</a> <a href="mailto:x@example.org">mail</a> <a href="//cdn.example.org/x.js">relative scheme</a>`;
  assert.deepEqual(extractLinks(html), ['https://example.org/a', 'https://example.org/i.png', 'http://example.net/']);
});

test('xmlns and other namespace strings are not links, text outside attributes is not read', () => {
  assert.deepEqual(extractLinks('<svg xmlns="http://www.w3.org/2000/svg"><a>https://example.org/prose</a></svg>'), []);
});

test('the documents the tour names become links into the repository', () => {
  const links = tourLinks({steps: [{doc: 'docs/a.md'}, {doc: 'docs/a.md'}, {doc: 'docs/adr/1.md'}]}, 'https://host.example/r/blob/main/');
  assert.deepEqual(links, ['https://host.example/r/blob/main/docs/a.md', 'https://host.example/r/blob/main/docs/adr/1.md']);
});

test('a failed link is reported with its reason and does not throw; a good one and a redirect pass', async () => {
  const answers = {'https://ok.example/': {status: 200}, 'https://gone.example/': {status: 404}, 'https://moved.example/': {status: 301}};
  const fetchImpl = async (url, {method}) => {
    if (url === 'https://down.example/') throw Object.assign(new Error('fetch failed'), {cause: {code: 'ENOTFOUND'}});
    return {status: answers[url].status, ok: answers[url].status < 300};
  };
  const result = await checkAll(['https://ok.example/', 'https://gone.example/', 'https://down.example/', 'https://moved.example/'], {fetchImpl, timeoutMs: 1000});
  assert.deepEqual(result.map(r => [r.url, r.ok]), [['https://ok.example/', true], ['https://gone.example/', false], ['https://down.example/', false], ['https://moved.example/', true]]);
  assert.match(result[1].reason, /404/);
  assert.match(result[2].reason, /ENOTFOUND/);
});
