// 양식 필드 상태: 문서별 필드 목록(현재 값). 값을 바꾸면 Rust가 외관을 다시 만들고 페이지를 다시 그린다.
import { create } from "zustand";
import { commands, describeError, type DocId, type FormField, type FormValue } from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";

interface FormState {
  /** 문서 → 필드 목록. 아직 받지 않았으면 없음. */
  fields: Record<DocId, FormField[]>;
  /** 필드 강조 표시(선택 도구에서). */
  highlight: boolean;
  load: (doc: DocId) => Promise<void>;
  set: (doc: DocId, id: string, value: FormValue) => Promise<boolean>;
  setHighlight: (on: boolean) => void;
  forgetDoc: (doc: DocId) => void;
}

const loading = new Set<DocId>();

export const useForm = create<FormState>((set, get) => ({
  fields: {},
  highlight: true,

  load: async (doc) => {
    if (loading.has(doc)) return;
    loading.add(doc);
    try {
      const list = await commands.formFields(doc);
      set((s) => ({ fields: { ...s.fields, [doc]: list } }));
    } catch (e) {
      useAnnots.setState({ error: describeError(e) });
    } finally {
      loading.delete(doc);
    }
  },

  set: async (doc, id, value) => {
    const field = get().fields[doc]?.find((f) => f.id === id);
    if (field && JSON.stringify(field.value) === JSON.stringify(value)) return true;
    // 화면에 바로 반영(다시 그린 페이지가 오기 전에도 입력칸 값이 맞게)
    set((s) => ({
      fields: { ...s.fields, [doc]: (s.fields[doc] ?? []).map((f) => (f.id === id ? { ...f, value } : f)) },
    }));
    try {
      const st = await commands.setField(doc, id, value);
      useAnnots.getState().apply(doc, st);
      return true;
    } catch (e) {
      useAnnots.setState({ error: describeError(e) });
      await get().load(doc);
      return false;
    }
  },

  setHighlight: (highlight) => set({ highlight }),
  forgetDoc: (doc) =>
    set((s) => {
      const fields = { ...s.fields };
      delete fields[doc];
      return { fields };
    }),
}));

// 실행 취소·페이지 작업·저장 등으로 편집 상태가 바뀌면, 양식이 있는 문서는 필드를 다시 받는다.
useAnnots.subscribe((s, prev) => {
  if (s.docs === prev.docs) return;
  const { fields, load } = useForm.getState();
  for (const doc of Object.keys(s.docs)) {
    const id = Number(doc) as DocId;
    if (s.docs[id] !== prev.docs[id] && (fields[id]?.length ?? 0) > 0) void load(id);
  }
});

export const isOn = (v: FormValue, on: string | null) => v.type === "state" && on !== null && v.value === on;
