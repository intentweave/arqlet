import {openDuck} from './duck-common.mjs';
export const info = {
  name: 'duckpgq',
  setup: 'B/C',
  version: () => 'DuckDB 2.0.1 (@duckdb/node-api 2.0.1-r.1) with the DuckPGQ community extension (SQL/PGQ)',
  license: 'MIT (DuckDB); DuckPGQ: see results file',
  source: 'https://github.com/cwida/duckpgq-extension (community extension duckpgq)',
  isArqlet: false,
};
export const open = opts => openDuck('pgq', opts);
