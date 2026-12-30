// 全局 Toast 状态（单条、2.2s 自动消失），由 TlToast 渲染。
import { reactive } from "vue";

export type ToastTone = "ok" | "warn" | "info";

export interface ToastState {
  visible: boolean;
  message: string;
  tone: ToastTone;
}

export const TOAST_DURATION = 2200;

const state = reactive<ToastState>({ visible: false, message: "", tone: "ok" });
let timer: ReturnType<typeof setTimeout> | null = null;

export function useToast(): {
  state: ToastState;
  show: (message: string, tone?: ToastTone) => void;
  hide: () => void;
} {
  function hide(): void {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    state.visible = false;
  }

  function show(message: string, tone: ToastTone = "ok"): void {
    if (timer) clearTimeout(timer);
    state.message = message;
    state.tone = tone;
    state.visible = true;
    timer = setTimeout(() => {
      state.visible = false;
      timer = null;
    }, TOAST_DURATION);
  }

  return { state, show, hide };
}

export function resetToastForTest(): void {
  if (timer) {
    clearTimeout(timer);
    timer = null;
  }
  state.visible = false;
  state.message = "";
  state.tone = "ok";
}
