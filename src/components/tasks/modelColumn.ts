// 保留本机行号、原始引号及分隔符。模型只看到选中的单元格文字。
export interface ModelColumn {
  cells: string[];
  quoted: boolean[];
  endings: string[];
  valid: boolean;
}

export function readColumn(source: string): ModelColumn {
  const column: ModelColumn = { cells: [], quoted: [], endings: [], valid: true };
  let pos = 0;
  while (pos < source.length) {
    const quoted = source[pos] === '"';
    let text = "";
    if (quoted) {
      pos++;
      while (pos < source.length) {
        if (source[pos] !== '"') text += source[pos++];
        else if (source[pos + 1] === '"') {
          text += '"';
          pos += 2;
        } else break;
      }
      if (source[pos++] !== '"') column.valid = false;
    } else {
      const start = pos;
      while (pos < source.length && !/[\r\n]/.test(source[pos])) pos++;
      text = source.slice(start, pos);
      if (/["\t,]/.test(text)) column.valid = false;
    }
    if (!column.valid || (pos < source.length && !/[\r\n]/.test(source[pos]))) {
      return { cells: source.split(/\r\n?|\n/), quoted: [], endings: [], valid: false };
    }
    const ending = source.startsWith("\r\n", pos) ? "\r\n" : source[pos] ?? "";
    column.cells.push(text);
    column.quoted.push(quoted);
    column.endings.push(ending);
    pos += ending.length;
  }
  return column;
}

export function writeColumn(source: ModelColumn, cells: string[]): string | null {
  if (!source.valid || cells.length !== source.cells.length) return null;
  const text = cells.map((cell, index) => {
    const quoted = source.quoted[index] || /["\t,\r\n]/.test(cell);
    const value = quoted ? '"' + cell.replaceAll('"', '""') + '"' : cell;
    return value + source.endings[index];
  }).join("");
  const check = readColumn(text);
  if (!check.valid || check.cells.length !== cells.length || check.cells.some((cell, i) => cell !== cells[i])) return null;
  return text;
}
