// One call at a time owns the process.

#[path = "support.rs"]
mod support;
use support::*;

struct View;

impl LiveView for View {
    const NAME: &'static str = "ui";
    type Assigns = Page;
    type Event = NoEvent;
    type Info = NoInfo;
    type MountInput = ();
    type ParamsInput = ();

    fn template() -> &'static Template<Page> {
        template()
    }

    fn prepare_mount(
        params: Payload<'_>,
        _: Payload<'_>,
        _: Payload<'_>,
        ctx: &mut MountCtx<'_>,
    ) -> Result<MountDecision<Self::MountInput, Page>, ViewError> {
        let title = params.get::<String>("title")?;
        Ok(ctx.view_ready(Page { title }).into())
    }

    async fn handle_event(
        _: NoEvent,
        page: Page,
        ctx: &mut ViewCtx<'_>,
    ) -> Result<ViewReady<Page>, LiveViewError> {
        let first = ctx.sleep(Duration::ZERO);
        let second = ctx.sleep(Duration::ZERO);
        first.await?;
        second.await?;
        Ok(ViewReady::new(page))
    }
}

register_live_view!(View);

fn main() {}
