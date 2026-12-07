import type { KeyboardEvent } from 'react';

export function handleTabListKeyDown<T extends string>(
  event: KeyboardEvent<HTMLElement>,
  ids: readonly T[],
  activeId: T,
  onSelect: (id: T) => void,
  getTabElementId: (id: T) => string,
) {
  const currentIndex = ids.indexOf(activeId);
  if (currentIndex === -1 || ids.length === 0) return;

  let nextIndex: number | null = null;
  switch (event.key) {
    case 'ArrowRight':
      nextIndex = (currentIndex + 1) % ids.length;
      break;
    case 'ArrowLeft':
      nextIndex = (currentIndex - 1 + ids.length) % ids.length;
      break;
    case 'Home':
      nextIndex = 0;
      break;
    case 'End':
      nextIndex = ids.length - 1;
      break;
    default:
      return;
  }

  event.preventDefault();
  const nextId = ids[nextIndex]!;
  onSelect(nextId);
  if (typeof document !== 'undefined') {
    document.getElementById(getTabElementId(nextId))?.focus();
  }
}
