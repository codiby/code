/** `claude-opus-5-5` → `Opus 5.5`, `sonnet[1m]` → `Sonnet 1M`; the rest as is. */
export function modelName(id: string): string {
  const match = id.match(
    /^(?:claude-)?(opus|sonnet|haiku|fable)(?:-(\d+)(?:-(\d{1,2})(?!\d))?)?.*?(\[1m\])?$/i,
  );
  if (match === null) {
    return id;
  }
  const [, family, major, minor, long] = match;
  const name = family![0]!.toUpperCase() + family!.slice(1).toLowerCase();
  const version = major ? ` ${major}${minor ? `.${minor}` : ''}` : '';
  return `${name}${version}${long ? ' 1M' : ''}`;
}
