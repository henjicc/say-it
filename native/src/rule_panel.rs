use super::*;
use crate::application::{local_rules_schema::LocalRule,local_rules_engine::validate_local_rule};
use crate::rules::{self, CATALOG};

#[derive(Clone, Copy, PartialEq)]
enum Confirm { Delete(usize), Reset }

#[derive(Clone, Copy)]
struct List {
    s: Studio,
    expanded: Signal<Option<usize>>,
    confirm: Signal<Option<Confirm>>,
    bulk: Signal<Option<bool>>,
    query: Signal<String>,
    limit: Signal<usize>,
}
#[derive(Clone, Copy)]
struct Item {
    list: List,
    i: usize,
    id: Stored<String>,
}
impl Item {
    fn read<T:Default>(self,get:impl FnOnce(&LocalRule)->T)->T{
        self.list.s.prefs.with(|p|p.rule_table.get(self.i).filter(|r|self.id.with(|id|id==&r.id)).map(get).unwrap_or_default())
    }
    fn change(self,set:impl FnOnce(&mut LocalRule)){
        self.list.s.prefs.update(|p|{
            if let Some(r)=p.rule_table.get_mut(self.i).filter(|r|self.id.with(|id|id==&r.id)){set(r)}
        })
    }
    fn field(self,name:&'static str,read:fn(&LocalRule)->String,write:fn(&mut LocalRule,String))->View{
        let draft=signal(None::<String>);
        let error=signal(String::new());
        let commit=move||{
            let Some(next)=draft.get_untracked() else{return};
            let Some(mut rule)=self.list.s.prefs.with_untracked(|p|p.rule_table.get(self.i).filter(|r|self.id.with(|id|id==&r.id)).cloned()) else{
                draft.set(None);error.set(String::new());return
            };
            if read(&rule)==next{draft.set(None);error.set(String::new());return}
            write(&mut rule,next);
            if let Err(e)=validate_local_rule(&rule){error.set(e);return}
            self.change(|r|*r=rule);
            draft.set(None);
            error.set(String::new())
        };
        view().flex_1().min_w(px(0.)).child(
            editor(name,name.to_owned(),28.,move||draft.get().unwrap_or_else(||self.read(read)),move|v|{error.set(String::new());draft.set(Some(v.into()))})
            .text_size(px(12.)).py(px(3.)).px(px(9.)).rounded(px(6.)).on_blur(commit).on_submit(move|_:&str|commit()))
        .child(when(move||!error.with(String::is_empty),move||text(move||error.get()).text_size(px(12.)).text_color(rgb(RED))))
    }
    fn flag(self,flag:char,title:&'static str)->View{
        let flip=move||self.change(|r|if r.flags.contains(flag){r.flags.retain(|v|v!=flag)}else{r.flags.push(flag)});
        view().flex_row().items_center().gap(px(4.)).child(checkbox(title,move||self.read(|r|r.flags.contains(flag)),flip))
            .child(action(title,flip).px(px(2.)).child(line(title,12.,theme().muted)))
    }
    fn remove(self)->View{
        tool("删除规则","M4 6h16M9 6V3h6v3m-9 0 1 15h10l1-15M10 10v7m4-7v7",move||self.list.confirm.set(Some(Confirm::Delete(self.i))))
    }
    fn details(self,find:bool,builtin:bool)->View{
        let t=theme();
        let skip=self.field("上下文黑名单（可选，逗号分隔，命中任一词就跳过本条规则）",|r|r.blacklist.join(", "),|r,v|r.blacklist=rules::terms(&v));
        let base=view().gap(px(7.)).pl(px(30.)).pb(px(12.));
        if find{
            return base.flex_row().child(self.field("别名（逗号分隔）",|r|r.aliases.join(", "),|r,v|r.aliases=rules::terms(&v))).child(skip)
        }
        base.child(self.field("规则名称",|r|r.name.clone(),|r,v|r.name=v))
            .child(view().flex_row().items_center().gap(px(8.)).child(self.field("正则表达式",|r|r.pattern.clone(),|r,v|r.pattern=v)).child(line("替换为",12.,t.muted))
                .child(self.field("留空 = 删除",|r|r.replacement.clone(),|r,v|r.replacement=v)))
            .child(skip)
            .child(view().flex_row().flex_wrap().gap(px(8.)).items_center().ml(px(-9.))
                .child(self.flag('g',"全局")).child(self.flag('i',"忽略大小写")).child(self.flag('m',"多行")).child(view().flex_1())
                .child(secondary("↑",move||self.list.shift(self.i,false)).w(px(26.)).h(px(26.)).px(px(0.)).disabled(move||self.list.adjacent(self.i,false).is_none()))
                .child(secondary("↓",move||self.list.shift(self.i,true)).w(px(26.)).h(px(26.)).px(px(0.)).disabled(move||self.list.adjacent(self.i,true).is_none()))
                .child(self.remove().disabled(builtin)))
    }
    fn row(self,find:bool,builtin:bool)->View{
        let t=theme();
        let open=move||self.list.expanded.get()==Some(self.i);
        let expand=move||{reveal();self.list.expanded.set((!untracked(open)).then_some(self.i))};
        let check=checkbox("启用规则",move||self.read(|r|r.enabled),move||self.change(|r|r.enabled=!r.enabled));
        let main=view().flex_row().items_center().gap(px(10.)).min_h(px(42.)).ml(px(-9.)).child(check);
        let main=if find{
            main.child(self.field("查找词，例如 克劳德",|r|r.find.clone(),|r,v|r.find=v))
                .child(line("→",13.,t.subtle))
                .child(self.field("替换为",|r|r.replacement.clone(),|r,v|r.replacement=v))
                .child(self.flag('i',"Aa").tooltip(line("忽略大小写",12.,t.fg)))
                .child(dynamic(move||{
                    let active=open()||self.read(|r|!r.aliases.is_empty()||!r.blacklist.is_empty());
                    action("别名与上下文黑名单",expand).tooltip(line("别名与上下文黑名单",12.,t.fg))
                        .px(px(0.)).w(px(30.)).child(glyph(icon_path(Page::Settings),if active{t.accent}else{t.muted},16.))
                }))
                .child(self.remove())
        }else{
            let note=untracked(||self.read(|r|r.note.clone()));
            main.child(action("编辑正则规则",expand).flex_1().min_w(px(0.)).justify_start().px(px(0.)).h(px(42.)).gap(px(10.))
                .child(text(move||self.read(|r|if r.name.is_empty(){"（未命名规则）".into()}else{r.name.clone()}))
                    .font_family(FONT).text_size(px(13.)).text_color(move||rgb(if self.read(|r|r.enabled){t.fg}else{t.subtle})).min_w(px(0.)).truncate())
                .when(builtin,|v|v.child(view().flex_none().rounded(px(5.)).px(px(6.)).py(px(2.)).bg(rgb(t.strong)).child(line("内置",10.,t.subtle))))
                .child(when(move||self.read(|r|validate_local_rule(r).is_err()),move||line("正则无效",11.,RED).flex_none()))
                .child(view().flex_1())
                .child(view().transition_transform().duration(duration(180.)).rotate(move||deg(if open(){90.}else{0.})).child(glyph(NEXT,t.faint,11.)))
                .when_some(note,|v,n|v.tooltip(line(n,12.,t.fg))))
        };
        view().child(main).child(when(open,move||self.details(find,builtin)))
            .when(find,|v|v.child(when(move||!open()&&self.read(|r|!r.aliases.is_empty()||!r.blacklist.is_empty()),move||
                text(move||self.read(|r|{
                    let mut summary=vec![];
                    if !r.aliases.is_empty(){summary.push(format!("别名：{}",r.aliases.join("、")))}
                    if !r.blacklist.is_empty(){summary.push(format!("黑名单：{}",r.blacklist.join("、")))}
                    summary.join("　")
                })).ml(px(28.)).text_size(px(11.)).text_color(rgb(t.subtle)).truncate())))
            .child(when(move||self.list.confirm.get()==Some(Confirm::Delete(self.i)),move||self.list.confirmation(Confirm::Delete(self.i))))
    }
}
impl List{
    fn reset(self){ self.expanded.set(None);self.confirm.set(None); }
    fn add(self,find:bool){
        self.reset();
        self.query.set(String::new());
        let mut pos=0;
        self.s.prefs.update(|p|{
            let rules=&mut p.rule_table;
            pos=if find{rules.len()}else{rules.iter().rposition(|r|!r.is_find_mode()).map_or(0,|i|i+1)};
            rules.insert(pos,rules::new_rule(find));
        });
        if !find{self.expanded.set(Some(pos))}
        else{self.limit.set((pos+1).max(50))}
    }
    fn adjacent(self,i:usize,down:bool)->Option<usize>{
        self.s.prefs.with(|p|{
            let list=&p.rule_table;
            if down{(i+1..list.len()).find(|&n|!list[n].is_find_mode())}
            else{(0..i.min(list.len())).rev().find(|&n|!list[n].is_find_mode())}
        })
    }
    fn shift(self,i:usize,down:bool){
        if let Some(j)=self.adjacent(i,down){
            self.confirm.set(None);
            self.s.prefs.update(|p|p.rule_table.swap(i,j));
            self.expanded.set(Some(j));
        }
    }
    fn confirmation(self,op:Confirm)->View{
        let title=if op==Confirm::Reset{"恢复默认会清除自定义规则。"}else{"确定删除这条规则？"};
        view().flex_row().gap(px(6.)).items_center().child(line(title,12.,RED).flex_1())
            .child(button("取消",false,move||self.confirm.set(None)))
            .child(button("确定",true,move||{
                self.reset();
                self.s.prefs.update(|p|match op{
                    Confirm::Delete(i)=>{
                        if p.rule_table.get(i).is_some_and(|r|!r.builtin) { p.rule_table.remove(i); }
                    }
                    Confirm::Reset=>p.rule_table=CATALOG.defaults.clone(),
                })
            }))
    }
    fn section(self,find:bool)->View{
        let t=theme();
        let shown=computed(move||{
            let q=if find{self.query.get().trim().to_lowercase()}else{String::new()};
            self.s.prefs.with(|p|p.rule_table.iter().enumerate().filter(|(_,r)|r.is_find_mode()==find && (q.is_empty()||
                [&r.find,&r.replacement].into_iter().chain(&r.aliases).chain(&r.blacklist).any(|s|s.to_lowercase().contains(&q))))
                .map(|(i,r)|(i,r.id.clone(),r.builtin)).collect::<Vec<_>>())
        });
        let count=computed(move||self.s.prefs.with(|p|p.rule_table.iter().filter(|r|r.is_find_mode()).count()));
        let control=move|label:&str,path:&str,f:Box<dyn Fn()>|action(label,f).border_1().border_color(rgb(t.edge)).bg(rgb(t.surface)).shadow_sm()
            .h(px(28.)).child(glyph(path,t.fg,14.)).child(line(label,12.,t.fg));
        view().gap(px(2.)).child(dynamic(move||{
            if find{group(&if count.get()>0{format!("查找替换（{} 条）",count.get())}else{"查找替换".into()}).pt(px(3.))}
            else{group("正则规则").pt(px(39.)).pb(px(8.))}
        })).when(find,|v|v.child(when(move||count.get()>10,move||
            editor("搜索查找替换",move||format!("搜索 {} 条查找替换词条…",count.get()),32.,move||self.query.get(),move|v|{
            self.query.set(v.into());self.limit.set(50)
        }))))
        .child(dynamic(move||{
            let items=shown.get();
            let limit=if find{self.limit.get()}else{items.len()};
            let rest=items.len().saturating_sub(limit);
            view().gap(px(2.)).children(items.into_iter().take(limit).map(|(i,id,builtin)|{
                Item{list:self,i,id:stored(id)}.row(find,builtin)
            })).when(rest>0,|v|v.child(secondary(&format!("显示更多（还有 {rest} 条）"),move||self.limit.update(|v|*v+=50))))
        }))
        .child(view().flex_row().flex_wrap().items_center().pt(px(8.)).gap(px(8.))
            .child(control(if find{"添加查找替换"}else{"添加正则规则"},"M5 12h14M12 5v14",Box::new(move||self.add(find))))
            .child(control(if find{"批量文本编辑"}else{"批量编辑正则"},"M5 2h10l4 4v16H5zM8 11h8M8 15h8M8 19h5M14 2v5h5",Box::new(move||{self.confirm.set(None);self.bulk.set(Some(find))})))
            .when(!find,|v|v.child(view().flex_1()).child(button("恢复内置默认",false,move||self.confirm.set(Some(Confirm::Reset))))))
        .when(!find,|v|v.child(when(move||self.confirm.get()==Some(Confirm::Reset),move||self.confirmation(Confirm::Reset))))
    }
    fn bulk_editor(self,find:bool)->AnyElement{
        let t=theme();
        let tab=signal(usize::from(!find));
        let original=[true,false].map(|kind|self.s.prefs.with_untracked(|p|rules::serialize(&p.rule_table,kind)));
        let drafts=original.map(signal);
        let error=signal(String::new());
        let confirmed=signal(false);
        let close=move||self.bulk.set(None);
        let apply=move||{
            let i=tab.get_untracked();
            let text=drafts[i].get_untracked();
            let original=self.s.prefs.with_untracked(|p|rules::serialize(&p.rule_table,i==0));
            if text==original{close();return}
            let next=match self.s.prefs.with_untracked(|p|rules::edited(&text,i==0,&p.rule_table)){Ok(v)=>v,Err(e)=>{error.set(e);return}};
            let replaces=self.s.prefs.with_untracked(|p|p.rule_table.iter().any(|r|!r.builtin && r.is_find_mode()==(i==0)));
            if replaces && !confirmed.get_untracked(){
                confirmed.set(true);error.set("将替换该类别的所有自定义规则，请确认保存。".into());return
            }
            self.reset();
            self.s.prefs.update(|p|p.rule_table=next);
            close()
        };
        let reset=move||{error.set(String::new());confirmed.set(false)};
        let phase=animated_value(if self.s.preview{1.}else{0.});
        let _=phase.timing(1.,duration(180.),Easing::Bezier(0.22,1.,0.36,1.));
        overlay().absolute().inset(px(0.)).items_center().justify_center().p(px(20.)).on_cancel(close)
        .child(view().absolute().inset(px(0.)).bg(rgba(if dark(){0x000000ad}else{0x0f172a4d})).bind_opacity(&phase).on_press(close))
        .child(view().w_full().max_w(px(672.)).max_h(relative(1.)).bg(rgb(t.overlay)).rounded(px(10.)).border_1().border_color(rgb(t.edge)).shadow(menu_shadow())
            .bind_opacity(&phase).bind_scale(&phase.mul(0.025).add(0.975))
            .child(view().flex_row().items_center().px(px(20.)).h(px(54.)).border_b_1().border_color(rgb(t.line))
                .child(line("批量文本编辑本地规则",15.,t.fg).font_weight(FontWeight::BOLD).flex_1()).child(tool("关闭",CLOSE,close)))
            .child(view().min_h(px(0.)).gap(px(12.)).p(px(20.))
                .child(view().w_full().max_w(px(336.)).child(segments(&["查找替换（热词/别名/黑名单）","自定义正则"],move||tab.get(),move|i|{reset();tab.set(i)})))
                .child(dynamic(move||{
                    let i=tab.get();
                    view().min_h(px(0.)).gap(px(10.)).child(line(if i==0{"每行一条　原词1, 别名2 = 替换词 ! 黑名单词1, 黑名单词2（# 开头为停用，[Aa] 开头表示区分大小写）。可直接粘贴数千条热词表。"}else{"/正则表达式/gi => 替换内容 ! 上下文黑名单　　# 停用"},12.,t.subtle))
                        .child(editor("批量文本编辑",if i==0{"// 示例\n克劳德, cloud = Claude ! weather, 天气\n[Aa] Go = Go语言"}else{"// 示例\n/\\bfoo\\b/gi => bar ! keepfoo"}.to_owned(),242.,move||drafts[i].get(),move|v|{reset();drafts[i].set(v.into())}).text_size(px(12.)))
                }))
                .child(when(move||!error.with(String::is_empty),move||text(move||error.get()).text_size(px(12.)).text_color(rgb(RED)))))
            .child(view().flex_row().items_center().gap(px(8.)).px(px(20.)).h(px(54.)).border_t_1().border_color(rgb(t.line))
                .child(text(move||format!("{}：{} 条",if tab.get()==0{"有效词条"}else{"自定义正则"},drafts[tab.get()].with(|v|rules::count_bulk_entries(v,tab.get()==0)))).text_size(px(12.)).text_color(rgb(t.subtle)).flex_1())
                .child(secondary("取消",close))
                .child(dynamic(move||button(if confirmed.get(){"确认保存"}else{"应用保存"},true,apply).h(px(28.))))))
        .into_element()
    }
}
fn trial(s:Studio)->View{
    let t=theme();
    let sample=signal("嗯那个，我我想说的是，这个功能其实挺好的额。".to_string());
    let output=signal(String::new());
    let error=signal(String::new());
    let epoch=signal(0u64);
    effect(move||{
        let rules=s.prefs.with(|p|p.rule_table.clone());
        let text=sample.get();
        let id=epoch.get_untracked()+1;
        epoch.set(id);
        spawn(async move{
            timer(std::time::Duration::from_millis(180)).await;
            if epoch.try_get()!=Some(id){return}
            let result=nsh_core::element::blocking(move||rules::run(&text,&rules)).await.map_err(|e|e.to_string()).and_then(|r|r);
            if epoch.try_get()!=Some(id){return}
            match result{
                Ok(value)=>{error.set(String::new());output.set(value)}
                Err(e)=>{output.set(String::new());error.set(e)}
            }
        });
    });
    view().gap(px(8.)).child(group("试运行"))
        .child(line("输入",12.,t.subtle))
        .child(editor("试运行输入",String::new(),90.,move||sample.get(),move|v|sample.set(v.into())))
        .child(line("输出",12.,t.subtle))
        .child(editor("试运行输出",String::new(),90.,move||output.get(),|_|{}).readonly(true).bg(rgb(t.bg)))
        .child(when(move||!error.with(String::is_empty),move||text(move||error.get()).text_size(px(12.)).text_color(rgb(RED))))
}
fn legacy(s:Studio)->View{
    let t=theme();
    let raw=signal(s.prefs.with_untracked(|p|p.substitutions.clone()));
    let issue=signal(s.prefs.with_untracked(|p|p.text_rules().err().unwrap_or_default()));
    view().gap(px(8.)).child(group("查找替换"))
        .child(line("旧版替换表存在格式错误，请修正后保存转换为新版规则表。",12.,t.muted))
        .child(editor("本地规则","查找 → 替换\n正则:表达式 → 替换".to_string(),180.,move||raw.get(),move|v|{issue.set(String::new());raw.set(v.into())}))
        .child(when(move||!issue.with(String::is_empty),move||text(move||issue.get()).text_color(rgb(RED)).text_size(px(12.))))
        .child(view().flex_row().gap(px(8.)).child(button("保存并转换",true,move||{
            let mut draft=s.prefs.get_untracked();
            draft.substitutions=raw.get_untracked();
            match draft.text_rules(){
                Err(e)=>issue.set(e),
                Ok(_)=>{issue.set(String::new());rules::upgrade(&mut draft);s.prefs.set(draft)}
            }
        })))
}
pub fn panel(s:Studio, dictation:bool)->View{
    let old=computed(move||s.prefs.with(|p|!p.substitutions.trim().is_empty()));
    let off=move||dictation && !old.get() && !s.prefs.with(|p|p.rules);
    view().transition_opacity().duration(duration(FAST)).opacity(move||if off(){0.45f32}else{1.})
        .pointer_events(move||if off(){PointerEvents::None}else{PointerEvents::Auto})
        .disabled(off)
        .child(dynamic(move||{
            if old.get(){return legacy(s)}
            let popup=s.preview.then(||std::env::args().nth(11)).flatten();
            let open=match popup.as_deref(){Some("ruleedit")=>Some(0),Some("rulefind")=>s.prefs.with_untracked(|p|p.rule_table.iter().position(LocalRule::is_find_mode)),_=>None};
            let list=List{s,expanded:signal(open),confirm:signal(None),bulk:signal((popup.as_deref()==Some("rulebulk")).then_some(true)),query:signal(String::new()),limit:signal(50)};
            view().child(list.section(true)).child(list.section(false)).child(trial(s))
                .child(dynamic(move||match list.bulk.get(){
                    Some(find)=>list.bulk_editor(find),
                    None=>view().into_element()
                }))
        }))
}

pub fn optimize(s:Studio, doc:crate::state::Document)->View{
    let t=theme();
    let shown=signal(s.preview && std::env::args().nth(11).as_deref()==Some("presets"));
    let close=move||shown.set(false);
    let disabled=move||s.busy.get().is_some() || doc.track.with(Vec::is_empty);
    let main=move||{
        if disabled() { return }
        if s.prefs.with_untracked(|p|!p.substitutions.trim().is_empty() || p.rule_table.iter().any(|r|r.enabled)){
            close();s.adjust_captions(rules::Adjustment::Enabled)
        }else{shown.set(true)}
    };
    let arrow=action("选择本地优化预设",move||shown.update(|v|*v=!*v)).w(px(24.)).px(px(0.)).h(px(28.)).disabled(disabled)
        .child(view().transition_transform().duration(duration(FAST)).rotate(move||deg(if shown.get(){180.}else{0.})).child(glyph(DOWN,t.subtle,12.)));
    let key=if cfg!(target_os="macos"){"⌘Z"}else{"Ctrl+Z"};
    view().flex_row().items_center()
        .child(action("本地优化",main).pr(px(6.)).h(px(28.)).disabled(disabled)
            .tooltip(text(move||{
                if doc.track.with(Vec::is_empty) { "当前没有可优化的字幕".into() }
                else {
                    s.prefs.with(|p|{
                        if !p.substitutions.trim().is_empty() {
                            match p.text_rules() {
                                Ok(list) if !list.is_empty() => format!("立即运行 {} 条已启用的本地规则（{key} 可撤销）", list.len()),
                                Ok(_) => "尚未启用本地规则，点击右侧箭头选择快捷预设".into(),
                                Err(_) => "旧版替换表存在格式错误，请前往「管理本地规则」修复".into(),
                            }
                        } else {
                            let enabled=p.rule_table.iter().filter(|r|r.enabled).count();
                            if enabled>0 { format!("立即运行 {enabled} 条已启用的本地规则（{key} 可撤销）") }
                            else { "尚未启用本地规则，点击右侧箭头选择快捷预设".into() }
                        }
                    })
                }
            }).font_family(FONT).text_size(px(12.)).text_color(rgb(t.fg)))
            .child(glyph("M3 18l14-14 3 3L6 21zM12 9l3 3M6 2v6M3 5h6M18 14v6M15 17h6",t.muted,14.))
            .child(line("本地优化",12.,t.fg)))
        .child(crate::timeline::menu(s,shown,arrow,false,224.,move||{
            let count=s.prefs.with_untracked(|p|{
                if !p.substitutions.trim().is_empty() {
                    p.text_rules().map(|list|list.iter().filter(|r|rules::custom(r)).count()).unwrap_or(0)
                }else{
                    p.rule_table.iter().filter(|r|rules::custom(r)).count()
                }
            });
            view().child(line("快捷预设",11.,t.subtle).mx(px(10.)).my(px(4.)))
                .children(CATALOG.presets.iter().map(move|preset|{
                    let custom=preset.id=="custom-find";
                    let path=match preset.id.as_str(){
                        "fillers"=>"M9 20l-6-6 11-11 7 7-10 10zM7 10l7 7M10 20h11",
                        "stutter"=>icon_path(Page::Settings),
                        "punctuation"=>"M3 13v4h18v-4",
                        _=>"M3 3h8v8H3zM13 13h8v8h-8zM7 14v4h3M14 7h4V4",
                    };
                    action(&preset.label,move||{close();s.adjust_captions(rules::Adjustment::Preset(preset))})
                        .gap(px(8.)).h(px(28.)).disabled(custom&&count==0)
                        .child(glyph(path,t.fg,14.)).child(line(&preset.label,12.,t.fg).flex_1())
                        .when(custom,|v|v.child(line(format!("{count} 条"),11.,t.subtle)))
                        .tooltip(line(&preset.description,12.,t.fg))
                }))
                .child(view().my(px(4.)).h(px(1.)).bg(rgb(t.line)))
                .child(action("管理本地规则",move||{close();s.modal.set(Some((Page::Lexicon,1)))}).justify_start().gap(px(8.)).h(px(28.))
                    .child(glyph(icon_path(Page::Settings),t.muted,14.)).child(line("管理本地规则…",12.,t.muted)))
        }))
}