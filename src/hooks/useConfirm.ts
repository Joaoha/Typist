import { create } from "zustand";

/** What a confirmation asks. Labels are already translated. */
export interface ConfirmOptions {
  title: string;
  message: string;
  /** The button that agrees. Defaults to "Confirm". */
  confirmLabel?: string;
  /** The button that backs out. Defaults to "Cancel". */
  cancelLabel?: string;
  /** For deletes and other actions that cannot be undone. */
  destructive?: boolean;
}

export interface ConfirmRequest extends ConfirmOptions {
  id: number;
  resolve: (confirmed: boolean) => void;
}

interface ConfirmState {
  /** Waiting confirmations; the first one is on screen. */
  queue: ConfirmRequest[];
  /** Mounted `ConfirmDialogHost`s. With none, nothing could answer. */
  hosts: number;
}

export const useConfirmStore = create<ConfirmState>(() => ({
  queue: [],
  hosts: 0,
}));

let nextId = 1;

/**
 * Ask the user to confirm, in the app's own dialog (rendered by
 * `ConfirmDialogHost`). Resolves `true` for the confirm button and `false`
 * for Cancel, Escape or a click outside.
 */
export const confirm = (options: ConfirmOptions): Promise<boolean> =>
  new Promise<boolean>((resolve) => {
    if (useConfirmStore.getState().hosts === 0) {
      console.warn("No confirmation dialog is mounted; treating as cancel");
      resolve(false);
      return;
    }
    const request: ConfirmRequest = { ...options, id: nextId++, resolve };
    useConfirmStore.setState((state) => ({
      queue: [...state.queue, request],
    }));
  });

/** Answer the confirmation on screen and show the next one, if any. */
export const settleConfirm = (id: number, confirmed: boolean): void => {
  const request = useConfirmStore.getState().queue.find((r) => r.id === id);
  if (!request) return;
  useConfirmStore.setState((state) => ({
    queue: state.queue.filter((r) => r.id !== id),
  }));
  request.resolve(confirmed);
};

/** Register a host; returns its unregister, which cancels what is left. */
export const registerConfirmHost = (): (() => void) => {
  useConfirmStore.setState((state) => ({ hosts: state.hosts + 1 }));
  return () => {
    const { hosts, queue } = useConfirmStore.getState();
    if (hosts <= 1) {
      useConfirmStore.setState({ hosts: 0, queue: [] });
      queue.forEach((request) => request.resolve(false));
    } else {
      useConfirmStore.setState({ hosts: hosts - 1 });
    }
  };
};

/** `const confirm = useConfirm(); if (await confirm({...})) ...` */
export const useConfirm = () => confirm;
