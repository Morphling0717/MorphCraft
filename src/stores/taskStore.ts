import { create } from "zustand";
import type { TaskBusFrame_Serialize, TaskSnapshot_Serialize } from "../bindings";

interface TaskStoreState {
  lastSeq: number;
  tasks: Record<string, TaskSnapshot_Serialize>;
  taskOrder: string[];
  dismissedIds: Set<string>;
  droppedOutOfOrderFrames: number;
  totalFramesReceived: number;
  applyFrame: (frame: TaskBusFrame_Serialize) => void;
  markDismissedLocal: (taskId: string) => void;
}

export const useTaskStore = create<TaskStoreState>((set) => ({
  lastSeq: 0,
  tasks: {},
  taskOrder: [],
  dismissedIds: new Set<string>(),
  droppedOutOfOrderFrames: 0,
  totalFramesReceived: 0,

  applyFrame: (frame) =>
    set((state) => {
      // Mathematical out-of-order guard: strictly discard stale or reordered frames
      if (frame.seq <= state.lastSeq) {
        return {
          droppedOutOfOrderFrames: state.droppedOutOfOrderFrames + 1,
        };
      }

      if (frame.kind === "fullSync") {
        const nextTasks: Record<string, TaskSnapshot_Serialize> = {};
        const nextOrder: string[] = [];
        for (const t of frame.tasks) {
          if (!state.dismissedIds.has(t.taskId)) {
            nextTasks[t.taskId] = t;
            nextOrder.push(t.taskId);
          }
        }
        return {
          lastSeq: frame.seq,
          tasks: nextTasks,
          taskOrder: nextOrder,
          totalFramesReceived: state.totalFramesReceived + 1,
        };
      }

      const nextTasks = { ...state.tasks };
      const nextOrder = [...state.taskOrder];
      const nextDismissed = new Set(state.dismissedIds);

      for (const removedId of frame.removedIds) {
        delete nextTasks[removedId];
        nextDismissed.add(removedId);
      }

      for (const updated of frame.updated) {
        if (nextDismissed.has(updated.taskId)) {
          continue;
        }
        if (!(updated.taskId in nextTasks)) {
          nextOrder.unshift(updated.taskId);
        }
        nextTasks[updated.taskId] = updated;
      }

      const filteredOrder = nextOrder.filter((id) => id in nextTasks);

      return {
        lastSeq: frame.seq,
        tasks: nextTasks,
        taskOrder: filteredOrder,
        dismissedIds: nextDismissed,
        totalFramesReceived: state.totalFramesReceived + 1,
      };
    }),

  markDismissedLocal: (taskId) =>
    set((state) => {
      const nextDismissed = new Set(state.dismissedIds);
      nextDismissed.add(taskId);
      const nextTasks = { ...state.tasks };
      delete nextTasks[taskId];
      return {
        dismissedIds: nextDismissed,
        tasks: nextTasks,
        taskOrder: state.taskOrder.filter((id) => id !== taskId),
      };
    }),
}));
