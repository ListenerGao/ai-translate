import { Pending } from "ait-wasm";

interface Task<T> {
  id: string;
  priority: number;
  run(signal: AbortSignal): Promise<T>;
}

interface Entry<T> {
  promise: Promise<T>;
  run(): Promise<void>;
  reject(reason: unknown): void;
  started: boolean;
}

// Rust 管排队顺序。浏览器保留 Promise 与网络请求，已开始的任务允许完成并写缓存。
export class Scheduler<T> {
  readonly #pending = new Pending();
  readonly #tasks = new Map<string, Entry<T>>();
  #running = 0;
  readonly #concurrency: number;

  constructor(concurrency: number) {
    this.#concurrency = concurrency;
  }

  enqueue(task: Task<T>): Promise<T> {
    const existing = this.#tasks.get(task.id);
    if (existing) {
      this.setPriority(task.id, task.priority);
      return existing.promise;
    }
    let resolve!: (value: T) => void;
    let reject!: (reason: unknown) => void;
    const promise = new Promise<T>((accept, fail) => {
      resolve = accept;
      reject = fail;
    });
    this.#tasks.set(task.id, {
      promise,
      reject,
      started: false,
      run: async () => {
        try {
          resolve(await task.run(new AbortController().signal));
        } catch (error) {
          reject(error);
        } finally {
          this.#tasks.delete(task.id);
          this.#running--;
          this.#pump();
        }
      },
    });
    this.#pending.update(task.id, task.priority);
    this.#pump();
    return promise;
  }

  cancel(id: string): void {
    if (!this.#pending.cancel(id)) return;
    this.#tasks.get(id)!.reject(new DOMException("任务已撤销", "AbortError"));
    this.#tasks.delete(id);
  }

  cancelWhere(predicate: (id: string) => boolean): void {
    for (const id of this.#tasks.keys()) {
      if (predicate(id)) this.cancel(id);
    }
  }

  setPriority(id: string, priority: number): void {
    if (this.#tasks.get(id)?.started === false) this.#pending.update(id, priority);
  }

  #pump(): void {
    while (this.#running < this.#concurrency) {
      const id = this.#pending.take_next();
      if (id === undefined) return;
      const entry = this.#tasks.get(id)!;
      entry.started = true;
      this.#running++;
      void entry.run();
    }
  }
}
