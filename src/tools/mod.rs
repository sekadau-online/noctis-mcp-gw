pub mod coord_claim;
pub mod coord_claim_ops;
pub mod coord_claim_preempt;
pub mod doc_render;
pub mod gw_status;
pub mod mem_recall;
pub mod mem_write;
pub mod output_list;
pub mod qa_common;
pub mod qa_inspect;
pub mod qa_viewports;

use crate::mcp::registry::ToolRegistry;

/// Daftarkan semua tool makro gateway di satu tempat (dipakai oleh server & `MAP.md` sync).
pub fn build_registry() -> ToolRegistry {
    let mut reg = ToolRegistry::new();
    reg.register(gw_status::GwStatusTool);
    reg.register(qa_inspect::QaInspectTool);
    reg.register(qa_viewports::QaViewportsTool);
    reg.register(doc_render::DocRenderTool);
    reg.register(output_list::OutputListTool);
    reg.register(mem_write::MemWriteTool);
    reg.register(mem_recall::MemRecallTool);
    reg.register(coord_claim::CoordClaimTool);
    reg
}
