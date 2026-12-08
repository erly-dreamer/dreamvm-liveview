// Owned captures and locals survive two awaits in both callback shapes.

#[path = "support.rs"]
mod support;
use support::*;

struct View;

impl LiveView for View {
    const NAME: &'static str = "ui";
    type Assigns = Page;
    type Event = NoEvent;
    type Info = NoInfo;
    type MountInput = String;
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
        let title = params.get::<String>("title")?;
        Ok(MountDecision::Continue(title))
    }

    async fn mount(
        title: Self::MountInput,
        ctx: &mut ViewCtx<'_>,
    ) -> Result<ViewReady<Page>, LiveViewError> {
        ctx.sleep(Duration::ZERO).await?;
        let node: String = ctx.apply("erlang", "node", &[] as &[i64]).await?;
        Ok(ViewReady::new(Page {
            title: title + &node,
        }))
    }

    async fn handle_event(
        _: NoEvent,
        page: Page,
        ctx: &mut ViewCtx<'_>,
    ) -> Result<ViewReady<Page>, LiveViewError> {
        let first: i64 = ctx.apply("erlang", "abs", &[-1]).await?;
        let second: i64 = ctx.apply("erlang", "abs", &[first]).await?;
        ctx.budget().nodes(1)?;
        let _ = second;
        Ok(ViewReady::new(page))
    }
}

register_live_view!(View);

fn main() {}
