import { useEffect, useState } from "react";

/** 応答がこれだけ無ければ、失われたとみなす。 */
const TIMEOUT_MS = 15_000;

function withTimeout<T>(response: Promise<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = window.setTimeout(() => reject(new Error("no response")), TIMEOUT_MS);
    response.then(resolve, reject).finally(() => window.clearTimeout(timer));
  });
}

/**
 * `fetch` を `intervalMs` ごとに呼び、最新の結果を返す。
 * 前回の応答を待ってから次を予約するので、処理が遅れても要求は溜まらない。
 * 失敗したときは前回の結果を返し続け、次の回でやり直す。
 * `key` が変わるとすぐに取り直す (それまでは前回の結果を返し続ける)。
 * `whileHidden` でなければ、画面が隠れている間は休む。
 */
export function usePoll<T>(
  fetch: () => Promise<T>,
  intervalMs: number,
  key: string,
  whileHidden = false,
): T | undefined {
  const [value, setValue] = useState<T>();
  useEffect(() => {
    let stopped = false;
    let timer: number | undefined;
    const tick = async () => {
      if (whileHidden || !document.hidden) {
        try {
          const next = await withTimeout(fetch());
          if (!stopped) setValue(next);
        } catch (error) {
          console.warn(error);
        }
      }
      if (!stopped) timer = window.setTimeout(tick, intervalMs);
    };
    void tick();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [fetch, intervalMs, key, whileHidden]);
  return value;
}
