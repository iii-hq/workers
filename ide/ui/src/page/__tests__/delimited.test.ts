import { describe, expect, it } from 'vitest'
import { columnLayout, type DelimitedTable, detectDelimiter, moveCell, parseDelimited, readDelimited } from '../delimited'

function table(path: string, text: string): DelimitedTable {
  const read = readDelimited(path, text)
  if (read.kind !== 'table') throw new Error(`expected a table, got ${read.kind}`)
  return read.table
}

describe('parseDelimited', () => {
  it('reads the first record as the header and the rest as rows', () => {
    const out = parseDelimited('name,price\napple,1\npear,2\n', ',')
    expect(out.header).toEqual(['name', 'price'])
    expect(out.rows).toEqual([['apple', '1'], ['pear', '2']])
    expect(out).toMatchObject({ columns: 2, moreRows: false, moreColumns: false, openQuoteLine: null })
  })

  it('keeps delimiters, line breaks and doubled quotes inside a quoted field', () => {
    const out = parseDelimited('a,b\r\n"x, y","line 1\nsays ""hi"""\r\n', ',')
    expect(out.rows).toEqual([['x, y', 'line 1\nsays "hi"']])
  })

  it('keeps a quote inside an unquoted field, and text after a closing quote', () => {
    expect(parseDelimited('a,b\n5" pipe,"x"y\n', ',').rows).toEqual([['5" pipe', 'xy']])
  })

  it('reads every line ending, a byte order mark and an empty last field', () => {
    expect(parseDelimited('\ufeffa,b\r1,\n3,4', ',')).toMatchObject({ header: ['a', 'b'], rows: [['1', ''], ['3', '4']] })
  })

  it('keeps an empty value that stands in quotes', () => {
    expect(parseDelimited('""\n1\n', ',')).toMatchObject({ header: [''], rows: [['1']] })
  })

  it('counts the lines of any line ending up to an open quote', () => {
    for (const end of ['\n', '\r', '\r\n']) expect(parseDelimited(`a,b${end}1,"x${end}`, ',').openQuoteLine).toBe(2)
  })

  it('skips blank lines between records, but keeps the empty values of a single column', () => {
    expect(parseDelimited('\n\na,b\n\n1,2\n\n', ',')).toMatchObject({ header: ['a', 'b'], rows: [['1', '2']] })
    expect(parseDelimited('a\n1\n\n3\n', ',').rows).toEqual([['1'], [''], ['3']])
  })

  it('is as wide as its widest record, not its header', () => {
    expect(parseDelimited('a\n1,2,3\n', ',').columns).toBe(3)
  })

  it('says where a quote that never closes was opened', () => {
    const out = parseDelimited('a,b\n1,2\n3,"oops\n5,6\n', ',')
    expect(out.openQuoteLine).toBe(3)
    expect(out.rows).toEqual([['1', '2'], ['3', 'oops\n5,6\n']])
  })

  it('stops at its limits and says so', () => {
    const out = parseDelimited('a,b,c\n1,2,3\n4,5,6\n7,8,9\n', ',', { rows: 2, columns: 2 })
    expect(out).toMatchObject({ header: ['a', 'b'], rows: [['1', '2'], ['4', '5']], columns: 2, moreRows: true, moreColumns: true })
    expect(parseDelimited('a\n1\n2\n', ',', { rows: 2, columns: 2 }).moreRows).toBe(false)
  })
})

describe('detectDelimiter', () => {
  it('finds what separates the fields', () => {
    expect(detectDelimiter('a,b\n1,2\n')).toBe(',')
    expect(detectDelimiter('name;price\napple;1,50\npear;2,25\n')).toBe(';')
    expect(detectDelimiter('a\tb\n1\t2\n')).toBe('\t')
    expect(detectDelimiter('a|b\n1|2\n')).toBe('|')
  })

  it('is not misled by a line that ends in the delimiter, decimal commas or a title', () => {
    expect(detectDelimiter('a;b\n1;2;\n3;4;\n')).toBe(';')
    expect(detectDelimiter('1,5;2,5\n3,5;4,5\n')).toBe(';')
    expect(detectDelimiter('Report\nname;price\napple;1\n')).toBe(';')
    expect(detectDelimiter('1,2\n3,4\n')).toBe(',')
    expect(detectDelimiter('Name, First;Age;City\nDoe, Jane;5;Bern\nRoe, Al;6;Ulm\n')).toBe(';')
    expect(detectDelimiter('a,b;c,d\n1,x;y,2\n')).toBe(',')
  })

  it('is not misled by a delimiter inside quotes, and falls back to a comma', () => {
    expect(detectDelimiter('"a;b;c",d\n"e;f;g",h\n')).toBe(',')
    expect(detectDelimiter('only one column\nof text\n')).toBe(',')
  })
})

describe('readDelimited', () => {
  it('always splits a .tsv at tabs', () => {
    expect(table('x.TSV', 'a,b\tc\n1,2\t3\n').header).toEqual(['a,b', 'c'])
  })

  it('follows the sep= line Excel writes, and leaves it out of the table', () => {
    expect(table('x.csv', 'sep=;\r\na;b\r\n1;2\r\n')).toMatchObject({ header: ['a', 'b'], rows: [['1', '2']] })
  })

  it('counts the sep= line when it names a line', () => {
    expect(table('x.csv', 'sep=;\na;b\n1;"x\n').openQuoteLine).toBe(3)
  })

  it('tells an empty file, a spreadsheet and another encoding from a table', () => {
    expect(readDelimited('x.csv', '').kind).toBe('empty')
    expect(readDelimited('x.csv', '\ufeff\r\n\n').kind).toBe('empty')
    expect(readDelimited('x.csv', 'PK\u0003\u0004\0\0').kind).toBe('sheet')
    expect(readDelimited('x.csv', '\ufffd\ufffd\u0011\u0871\0\0').kind).toBe('sheet')
    expect(readDelimited('x.csv', '\ufffd\ufffda\0,\0b\0\n\0').kind).toBe('encoding')
    expect(table('x.csv', 'name,city\nK\0im,Bern\nLea,Z\ufffdrich\n').rows).toHaveLength(2)
  })
})

it('reads hostile text in a moment', () => {
  const start = performance.now()
  for (const piece of ['"', ',', '\r', '"a', '\0', ';\n']) readDelimited('x.csv', piece.repeat(1_000_000))
  expect(performance.now() - start).toBeLessThan(10_000)
}, 30_000)

describe('columnLayout', () => {
  it('sizes columns by their content within bounds, and spots numbers', () => {
    const out = columnLayout(parseDelimited(`id,note,empty\n1,${'x'.repeat(500)},\n-2.5,short,\n`, ','))
    expect(out.numeric).toEqual([true, false, false])
    const widths = out.offsets.slice(1).map((end, at) => end - out.offsets[at])
    expect(widths[0]).toBe(72)
    expect(widths[1]).toBe(360)
    expect(widths[2]).toBeGreaterThanOrEqual(72)
  })
})

describe('moveCell', () => {
  const size = { rows: 100, columns: 5, page: 10 }
  it('walks the table and stops at its edges', () => {
    expect(moveCell('ArrowDown', { row: 0, column: 0 }, size)).toEqual({ row: 1, column: 0 })
    expect(moveCell('ArrowUp', { row: 0, column: 0 }, size)).toEqual({ row: 0, column: 0 })
    expect(moveCell('ArrowRight', { row: 3, column: 4 }, size)).toEqual({ row: 3, column: 4 })
    expect(moveCell('PageDown', { row: 95, column: 1 }, size)).toEqual({ row: 99, column: 1 })
    expect(moveCell('Home', { row: 9, column: 3 }, size)).toEqual({ row: 9, column: 0 })
    expect(moveCell('End', { row: 9, column: 3 }, size)).toEqual({ row: 9, column: 4 })
  })

  it('starts at the first cell and leaves other keys alone', () => {
    expect(moveCell('ArrowDown', null, size)).toEqual({ row: 0, column: 0 })
    expect(moveCell('a', { row: 0, column: 0 }, size)).toBeNull()
    expect(moveCell('ArrowDown', null, { rows: 0, columns: 2, page: 1 })).toBeNull()
  })
})
