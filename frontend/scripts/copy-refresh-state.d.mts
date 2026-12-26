export type Row = Record<string, Record<string, string>>;
export function rowsToCopy(path: string, now?: number): Generator<Row>;
export function copy(rows: Iterable<Row>, put: (row: Row) => Promise<boolean>): Promise<{ copied: number; kept: number }>;
