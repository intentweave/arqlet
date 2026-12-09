import {openDuck} from './duck-common.mjs';
export const info = {
  name: 'duckdb',
  setup: 'B/C',
  version: () => 'DuckDB 2.0.1 (@duckdb/node-api 2.0.1-r.1), plain SQL',
  license: 'MIT',
  source: 'https://github.com/duckdb/duckdb-node-neo (npm @duckdb/node-api)',
  isArqlet: false,
};
export const open = opts => openDuck('sql', opts);
