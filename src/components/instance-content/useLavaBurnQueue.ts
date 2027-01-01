import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import type { InstanceContentItemDto_Serialize } from "../../bindings";

export interface LavaBurnEntry {
  item: InstanceContentItemDto_Serialize;
  expiresAtMs: number;
}

interface UseLavaBurnQueueOptions {
  delayMs?: number;
  onExecuteDelete: (item: InstanceContentItemDto_Serialize) => Promise<void>;
}

export function useLavaBurnQueue({
  delayMs = 5000,
  onExecuteDelete,
}: UseLavaBurnQueueOptions) {
  const [entries, setEntries] = useState<LavaBurnEntry[]>([]);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const onExecuteDeleteRef = useRef(onExecuteDelete);
  onExecuteDeleteRef.current = onExecuteDelete;

  const timersRef = useRef<Map<string, number>>(new Map());
  const pendingItemsRef = useRef<Map<string, InstanceContentItemDto_Serialize>>(
    new Map(),
  );

  const commitPath = useCallback((relativePath: string) => {
    const timer = timersRef.current.get(relativePath);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      timersRef.current.delete(relativePath);
    }
    const target = pendingItemsRef.current.get(relativePath);
    if (!target) return;
    pendingItemsRef.current.delete(relativePath);
    setEntries((prev) =>
      prev.filter((entry) => entry.item.relativePath !== relativePath),
    );
    void onExecuteDeleteRef.current(target);
  }, []);

  const stageLavaDestroy = useCallback(
    (item: InstanceContentItemDto_Serialize) => {
      const path = item.relativePath;
      const existingTimer = timersRef.current.get(path);
      if (existingTimer !== undefined) {
        window.clearTimeout(existingTimer);
      }
      const expiresAtMs = Date.now() + delayMs;
      pendingItemsRef.current.set(path, item);
      setNowMs(Date.now());
      setEntries((prev) => [
        ...prev.filter((e) => e.item.relativePath !== path),
        { item, expiresAtMs },
      ]);

      const timerId = window.setTimeout(() => {
        commitPath(path);
      }, delayMs);
      timersRef.current.set(path, timerId);
    },
    [commitPath, delayMs],
  );

  const undoLavaDestroy = useCallback((relativePath: string) => {
    const timer = timersRef.current.get(relativePath);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      timersRef.current.delete(relativePath);
    }
    pendingItemsRef.current.delete(relativePath);
    setEntries((prev) =>
      prev.filter((entry) => entry.item.relativePath !== relativePath),
    );
  }, []);

  const undoLatestLavaDestroy = useCallback(() => {
    const latest = entries[entries.length - 1];
    if (latest) {
      undoLavaDestroy(latest.item.relativePath);
    }
  }, [entries, undoLavaDestroy]);

  const flushAllLavaDestroyNow = useCallback(() => {
    for (const timer of timersRef.current.values()) {
      window.clearTimeout(timer);
    }
    timersRef.current.clear();
    const toCommit = Array.from(pendingItemsRef.current.values());
    pendingItemsRef.current.clear();
    setEntries([]);
    for (const item of toCommit) {
      void onExecuteDeleteRef.current(item);
    }
  }, []);

  // Tick 250ms countdown only while at least one item sits in the Lava Ember buffer
  useEffect(() => {
    if (entries.length === 0) return;
    const id = window.setInterval(() => {
      setNowMs(Date.now());
    }, 250);
    return () => window.clearInterval(id);
  }, [entries.length]);

  // If the user closes the Chest while items are still waiting in the 5s ember buffer,
  // flush them immediately so closing the chest never drops an intended deletion!
  useEffect(() => {
    const timersMap = timersRef.current;
    const itemsMap = pendingItemsRef.current;
    return () => {
      for (const timer of timersMap.values()) {
        window.clearTimeout(timer);
      }
      timersMap.clear();
      const remaining = Array.from(itemsMap.values());
      itemsMap.clear();
      for (const item of remaining) {
        void onExecuteDeleteRef.current(item);
      }
    };
  }, []);

  const hiddenPaths = useMemo(
    () => new Set(entries.map((e) => e.item.relativePath)),
    [entries],
  );

  const latestEntry = entries[entries.length - 1] ?? null;
  const latestRemainingSec = latestEntry
    ? Math.max(1, Math.ceil((latestEntry.expiresAtMs - nowMs) / 1000))
    : 0;

  return {
    lavaEntries: entries,
    hiddenLavaPaths: hiddenPaths,
    latestLavaEntry: latestEntry,
    latestRemainingSec,
    stageLavaDestroy,
    undoLavaDestroy,
    undoLatestLavaDestroy,
    flushAllLavaDestroyNow,
  };
}
