/**
 * Work that exists only on screen, such as a resource editor with changes.
 * A restart for an update asks first while anything is registered here.
 */
const open = new Set<string>();

export function markUnsaved(key: string, unsaved: boolean) {
  if (unsaved) open.add(key);
  else open.delete(key);
}

export const hasUnsaved = () => open.size > 0;
