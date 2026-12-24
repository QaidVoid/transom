//! The pictures of clients as the renderer sees them.

use smithay::{
    backend::renderer::{
        element::{
            Element, Id, Kind, RenderElement, UnderlyingStorage,
            surface::WaylandSurfaceRenderElement,
        },
        gles::{GlesError, GlesFrame, GlesRenderer},
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform, user_data::UserDataMap},
};

/// The picture of one surface.
///
/// When it is stretched, the renderer mixes neighboring pixels. A change is then
/// seen a bit outside of the part that the client names, so that part is larger
/// here.
#[derive(Debug)]
pub(crate) struct SurfacePicture(WaylandSurfaceRenderElement<GlesRenderer>);

impl From<WaylandSurfaceRenderElement<GlesRenderer>> for SurfacePicture {
    fn from(element: WaylandSurfaceRenderElement<GlesRenderer>) -> Self {
        Self(element)
    }
}

/// How far a change spreads when a picture is drawn with another size.
fn spread(from: Size<f64, Buffer>, to: Size<i32, Physical>, transform: Transform) -> i32 {
    let from = transform.transform_size(from);
    let to = to.to_f64();
    if (from.w, from.h) == (to.w, to.h) {
        return 0;
    }
    let factor = (to.w / from.w).max(to.h / from.h);
    (factor / 2.0).ceil().max(1.0) as i32
}

impl Element for SurfacePicture {
    fn id(&self) -> &Id {
        self.0.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.0.current_commit()
    }

    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.0.location(scale)
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.0.src()
    }

    fn transform(&self) -> Transform {
        self.0.transform()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.0.geometry(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        let damage = self.0.damage_since(scale, commit);
        let size = self.geometry(scale).size;
        let spread = spread(self.src().size, size, self.transform());
        if spread == 0 {
            return damage;
        }
        let whole = Rectangle::from_size(size);
        let parts = damage.iter().filter_map(|part| {
            let start = part.loc - Point::from((spread, spread));
            let size = part.size + Size::from((2 * spread, 2 * spread));
            Rectangle::new(start, size).intersection(whole)
        });
        parts.collect()
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.0.opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.0.alpha()
    }

    fn kind(&self) -> Kind {
        self.0.kind()
    }
}

impl RenderElement<GlesRenderer> for SurfacePicture {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let element = &self.0;
        RenderElement::<GlesRenderer>::draw(element, frame, src, dst, damage, opaque_regions, cache)
    }

    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        self.0.underlying_storage(renderer)
    }
}
