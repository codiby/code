const ACCENTS: Record<string, string> = {
  á: 'a',
  é: 'e',
  í: 'i',
  ó: 'o',
  ú: 'u',
  ü: 'u',
  ñ: 'n',
};

/**
 * Minúsculas y sin acentos, para que «bugf» encuentre «BUG-F58» y «sesion»
 * encuentre «Sesión». A mano en vez de con `String.normalize('NFD')`: Hermes
 * no garantiza esa API, y fallar aquí dejaría el buscador sin encontrar nada.
 */
export function fold(text: string): string {
  let out = '';
  for (const char of text.toLowerCase()) {
    out += ACCENTS[char] ?? char;
  }
  return out;
}
