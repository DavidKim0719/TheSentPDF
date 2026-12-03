import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import type { DocId } from "../../ipc/api";
import { useAnnots } from "../../stores/annotStore";
import { useDocument } from "../../stores/documentStore";

/** 저장. `as`면 저장 위치를 묻는다. 저장했으면 true. */
export async function saveDoc(doc: DocId, as = false): Promise<boolean> {
  const tab = useDocument.getState().tabs.find((t) => t.doc.id === doc);
  if (!tab) return false;
  let target: string | undefined;
  if (as) {
    const picked = await saveDialog({
      defaultPath: tab.doc.path,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!picked) return false;
    target = picked.toLowerCase().endsWith(".pdf") ? picked : `${picked}.pdf`;
  }
  const path = await useAnnots.getState().save(doc, target);
  if (path === null) return false;
  if (path !== tab.doc.path) useDocument.getState().setPath(doc, path);
  return true;
}
