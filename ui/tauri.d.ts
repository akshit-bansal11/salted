// Tauri injects window.__TAURI__ (app.withGlobalTauri: true). Only what the page uses.
interface Window {
  __TAURI__: {
    core: {
      invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
    };
    event: {
      listen<T>(event: string, cb: (e: { payload: T }) => void): Promise<() => void>;
    };
  };
}
