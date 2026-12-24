/** A syntax error of the text: `line` and `column` count from 1. */
export class ParseError extends Error {
  constructor(message, line, column) {
    super(`line ${line}, column ${column}: ${message}`);
    this.name = 'ParseError';
    this.line = line;
    this.column = column;
    this.detail = message;
  }
}
