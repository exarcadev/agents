/** What you're typing, kept until it's sent: also when you look at another
    project, delete one, or quit the app. */
const key = (id: string) => `exarca-agents.draft.${id}`;

export const draftOf = (id: string) => localStorage.getItem(key(id)) ?? undefined;

export function keepDraft(id: string, text: string | undefined) {
  if (text) localStorage.setItem(key(id), text);
  else localStorage.removeItem(key(id));
}
