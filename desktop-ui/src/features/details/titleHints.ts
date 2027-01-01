/** Name and artwork from the card that was clicked, for the details page to show while it loads. */
export type TitleHint = { name: string; logo?: string | null; background?: string | null };
const hints = new Map<string, TitleHint>();

export function rememberTitle(type: string, id: string, hint: TitleHint) {
  const key = `${type}:${id}`;
  hints.delete(key);
  hints.set(key, { name: hint.name, logo: hint.logo, background: hint.background });
  if (hints.size > 300) hints.delete(hints.keys().next().value!);
}

export function titleHint(type: string, id: string) { return hints.get(`${type}:${id}`); }
