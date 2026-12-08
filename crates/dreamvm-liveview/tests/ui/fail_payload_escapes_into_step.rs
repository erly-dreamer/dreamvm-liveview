// A payload borrows the caller heap, which moves once the step suspends.

#[path = "support.rs"]
mod support;
use support::*;

struct View;

impl LiveView for View {
    const NAME: &'static str = "ui";
    type Assigns = Page;
    type Event = NoEvent;
    type Info = NoInfo;
    type MountInput = Payload<'static>;
    type ParamsInput = ();

    fn template() -> &'static Template<Page> {
        template()
    }

    fn prepare_mount(
        params: Payload<'_>,
        _: Payload<'_>,
        _: Payload<'_>,
        _: &mut MountCtx<'_>,
    ) -> Result<MountDecision<Self::MountInput, Page>, ViewError> {
        Ok(MountDecision::Continue(params))
    }

    async fn handle_event(
        _: NoEvent,
        page: Page,
        ctx: &mut ViewCtx<'_>,
    ) -> Result<ViewReady<Page>, LiveViewError> {
        ctx.sleep(Duration::ZERO).await?;
        Ok(ViewReady::new(page))
    }
}

register_live_view!(View);

fn main() {}
