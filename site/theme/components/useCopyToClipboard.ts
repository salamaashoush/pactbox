import { useCallback, useEffect, useRef, useState } from 'react';

async function writeClipboardText(text: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall back to execCommand when Clipboard API is unavailable or denied.
    }
  }
  if (typeof document === 'undefined') return false;
  const textarea = document.createElement('textarea');
  textarea.value = text;
  textarea.setAttribute('readonly', '');
  textarea.style.position = 'fixed';
  textarea.style.opacity = '0';
  textarea.style.pointerEvents = 'none';
  document.body.appendChild(textarea);
  textarea.select();
  try {
    return document.execCommand('copy');
  } catch {
    return false;
  } finally {
    document.body.removeChild(textarea);
  }
}

export function useCopyToClipboard(resetMs = 1800) {
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const timerRef = useRef<number | null>(null);

  const clearTimer = useCallback(() => {
    if (timerRef.current !== null && typeof window !== 'undefined') {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  useEffect(() => clearTimer, [clearTimer]);

  const reset = useCallback(() => {
    clearTimer();
    setCopiedKey(null);
  }, [clearTimer]);

  const copy = useCallback(
    async (text: string, key = 'default') => {
      const ok = await writeClipboardText(text);
      if (!ok) return false;
      clearTimer();
      setCopiedKey(key);
      if (typeof window !== 'undefined') {
        timerRef.current = window.setTimeout(() => {
          setCopiedKey(null);
          timerRef.current = null;
        }, resetMs);
      }
      return true;
    },
    [clearTimer, resetMs],
  );

  return {
    copied: copiedKey !== null,
    copiedKey,
    copy,
    reset,
  };
}
