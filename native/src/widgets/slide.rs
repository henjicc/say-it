use nsh_core::prelude::*;

// 每次切换只保留旧、新两个实例，退场层立即退出命中测试和无障碍树。
// 新层按序号复用，退场计时器不能卸载下一次切换的内容。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideMotion {
    None,
    Main(bool),
    Guide(bool),
    Horizontal(bool),
    Vertical(bool),
}
struct Slide {
    vertical: bool,
    start: f32,
    end: f32,
    enter: f32,
    leave: f32,
    fade_in: f32,
    exit_easing: Easing,
}

impl SlideMotion {
    fn spec(self) -> Slide {
        let (next, start, end, enter, leave) = match self {
            Self::None => (true, 0., 0., 0., 0.),
            Self::Main(next) => (next, 20., 14., 320., 260.),
            Self::Guide(next) => (next, 48., 48., 380., 340.),
            Self::Horizontal(next) => (next, 16., 12., 280., 230.),
            Self::Vertical(next) => (next, 12., 8., 280., 230.),
        };
        let guide = matches!(self, Self::Guide(_));
        Slide {
            vertical: matches!(self, Self::Vertical(_)),
            start: if next { start } else { -start },
            end: if next { -end } else { end },
            enter,
            leave,
            fade_in: if guide { enter } else { enter * 0.55 },
            exit_easing: if guide {
                ENTER
            } else {
                Easing::Bezier(0.32, 0., 0.25, 1.)
            },
        }
    }
}
const ENTER: Easing = Easing::Bezier(0.22, 1., 0.36, 1.);

#[derive(Clone, Copy)]
struct Outgoing(nsh_core::element::Memo<bool>);

// 锚定弹层由窗口单独合成，不继承父视图的命中测试状态。
pub fn outgoing() -> bool {
    nsh_core::element::use_context::<Outgoing>().is_some_and(|v| v.0.get())
}

pub fn cross_slide<K: Copy + PartialEq + 'static>(
    fill: bool,
    key: impl Fn() -> K + 'static,
    direction: impl Fn(K, K) -> SlideMotion + 'static,
    render: impl Fn(K) -> View + 'static,
) -> View {
    #[derive(Clone, Copy, PartialEq)]
    struct Layer<K> {
        id: u64,
        key: K,
        enter: Option<SlideMotion>,
        leave: Option<SlideMotion>,
    }
    let initial = nsh_core::element::untracked(&key);
    let active = signal(vec![Layer {
        id: 0,
        key: initial,
        enter: None,
        leave: None,
    }]);
    effect(move || {
        let next = key();
        let mut last = active.with_untracked(|v| *v.last().expect("有当前页"));
        if next == last.key {
            return;
        }
        let enter = (!reduce_motion())
            .then(|| direction(last.key, next))
            .filter(|motion| !matches!(motion, SlideMotion::None));
        let id = last.id + 1;
        let new = Layer {
            id,
            key: next,
            enter,
            leave: None,
        };
        if let Some(motion) = enter {
            last.leave = enter;
            active.set(vec![last, new]);
            spawn(async move {
                timer(std::time::Duration::from_millis(motion.spec().enter as u64)).await;
                if active
                    .try_get()
                    .is_some_and(|v| v.last().is_some_and(|v| v.id == id))
                {
                    active.try_set(vec![new]);
                }
            });
        } else {
            active.set(vec![new]);
        }
    });
    let render = std::rc::Rc::new(render);
    view()
        .w_full()
        .min_w(px(0.))
        .when(fill, |v| v.flex_1().min_h(px(0.)).overflow_hidden())
        .child(each(
            move || active.get(),
            |item| item.id,
            move |item, _| {
                let layer = item.get_untracked();
                let leaving = move || item.with(|v| v.leave.is_some());
                let parent = nsh_core::element::use_context::<Outgoing>();
                let retired = computed(move || leaving() || parent.is_some_and(|v| v.0.get()));
                nsh_core::element::provide_context(Outgoing(retired));
                let opacity = animated_value(if layer.enter.is_some() { 0. } else { 1. });
                let x = animated_value(0.);
                let y = animated_value(0.);
                if let Some(motion) = layer.enter {
                    let spec = motion.spec();
                    let axis = if spec.vertical { y } else { x };
                    axis.set(spec.start);
                    let _ = axis.timing(0., spec.enter, ENTER);
                    let _ = opacity.timing(1., spec.fade_in, ENTER);
                }
                effect(move || {
                    if let Some(motion) = item.get().leave {
                        let Slide {
                            vertical,
                            end: offset,
                            leave: ms,
                            exit_easing: ease,
                            ..
                        } = motion.spec();
                        let _ = opacity.timing(0., ms, ease);
                        let _ = x.timing(if vertical { 0. } else { offset }, ms, ease);
                        let _ = y.timing(if vertical { offset } else { 0. }, ms, ease);
                    }
                });
                let render = render.clone();
                view()
                    .w_full()
                    .when(fill, |v| v.absolute().top(px(0.)).left(px(0.)).h_full())
                    .when(!fill, |v| {
                        v.flex_none().h(move || {
                            if leaving() {
                                px(0.).into()
                            } else {
                                Length::Auto
                            }
                        })
                    })
                    .accessibility_elements_hidden(leaving)
                    .pointer_events(move || {
                        if leaving() {
                            nsh_core::PointerEvents::None
                        } else {
                            nsh_core::PointerEvents::Auto
                        }
                    })
                    .bind_opacity(&opacity)
                    .bind_translate_x(&x)
                    .bind_translate_y(&y)
                    .child(dynamic(move || {
                        render(layer.key).when(!fill, |v| v.flex_none())
                    }))
            },
        ))
}
