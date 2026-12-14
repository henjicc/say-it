//! 屏幕上下文专词与英文标识符抽取、拼音键映射以及全局/学习词库融合。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::active_app_context::redact_sensitive_text;
use crate::application::learning::LearningRule;
use crate::ime::rime::SessionHotwordEntry;
use crate::providers::capabilities::HotwordEntry;

/// 单次屏幕文本最多提取的热词条目数，避免稀释主词库。
pub(crate) const MAX_SCREEN_HOTWORDS: usize = 240;
/// 融合全局热词、学习词库与历史窗口衰减队列后的总会话热词上限。
pub(crate) const MAX_TOTAL_SESSION_HOTWORDS: usize = 300;

/// 中文停用词：高频虚词、代词、连接词，避免被 n-gram 误抽成屏幕专词。
const ZH_STOPWORDS: &[&str] = &[
    "我们", "你们", "他们", "她们", "它们", "自己", "大家", "这个", "那个", "这些", "那些",
    "这里", "那里", "什么", "怎么", "为什么", "因为", "所以", "但是", "可是", "不过", "如果",
    "虽然", "而且", "并且", "或者", "还是", "以及", "已经", "正在", "可以", "应该", "需要",
    "能够", "可能", "必须", "没有", "不是", "就是", "都是", "也是", "只是", "只有",
    "只要", "一下", "一些", "一个", "一样", "一直", "一起", "一般", "非常", "比较", "时候",
    "现在", "今天", "明天", "昨天", "之前", "之后", "里面", "外面", "上面", "下面", "开始",
    "结束", "继续", "完成", "进行", "使用", "通过", "关于", "对于", "根据", "按照", "比如",
    "例如", "包括", "相关", "问题", "情况", "方式", "方法", "内容", "信息", "功能", "系统",
    "支持", "默认", "当前", "确认", "点击", "打开", "关闭", "保存", "取消", "确定",
    "输入", "输出", "返回", "处理", "查看", "显示", "隐藏", "设置", "选项", "状态", "结果",
    "应用", "窗口", "备注", "收到", "还有", "选中", "文本", "文字", "光标", "附近",
    "已脱敏", "脱敏密钥", "脱敏手机", "脱敏证件", "脱敏卡号",
];

/// 常见英文停用词与关键字，避免把普通英文语法词注入拼音候选首位。
const EN_STOPWORDS: &[&str] = &[
    "the", "and", "for", "that", "this", "with", "from", "have", "will", "your", "are", "was",
    "were", "been", "not", "but", "you", "all", "can", "had", "her", "one", "our", "out", "use",
    "get", "set", "let", "var", "const", "pub", "fn", "def", "class", "struct", "enum", "impl",
    "trait", "type", "return", "true", "false", "null", "none", "some", "self", "super", "crate",
    "import", "export", "default", "async", "await", "match", "else", "elif", "while", "loop",
    "break", "continue", "try", "catch", "throw", "new", "void", "int", "str", "bool", "float",
    "string", "number", "object", "array", "public", "private", "protected", "static", "final",
    "http", "https", "www", "com", "org", "net", "html", "json", "yaml", "toml", "txt", "log",
];

/// 内置高频单字拼音表（无外部依赖兜底；运行时可由 `rime-ice` 的 `8105.dict.yaml` 增量补全至 8105 字）。
/// 格式：`(拼音, 同音字集合)`，初始化时展开为 `HashMap<char, String>`。
const BUILTIN_PINYIN_GROUPS: &[(&str, &str)] = &[
    ("a", "阿啊"),
    ("ai", "爱哀埃矮艾碍"),
    ("an", "安按案暗岸"),
    ("ang", "昂"),
    ("ao", "奥傲澳熬"),
    ("ba", "吧把八巴拔爸霸"),
    ("bai", "白百拜败摆"),
    ("ban", "版办半班板搬伴"),
    ("bang", "帮榜绑棒"),
    ("bao", "包保报宝暴爆抱薄"),
    ("bei", "北备背倍被贝悲"),
    ("ben", "本奔笨"),
    ("beng", "崩泵"),
    ("bi", "比必笔闭币避壁毕"),
    ("bian", "编变边便辨遍"),
    ("biao", "标表"),
    ("bie", "别"),
    ("bin", "宾滨"),
    ("bing", "并病冰兵"),
    ("bo", "播波博伯薄"),
    ("bu", "不部步补布捕"),
    ("ca", "擦"),
    ("cai", "采材才财彩菜猜"),
    ("can", "参残餐灿"),
    ("cang", "仓藏沧"),
    ("cao", "操草槽"),
    ("ce", "测策册侧"),
    ("ceng", "层曾"),
    ("cha", "查差插茶察"),
    ("chai", "拆柴"),
    ("chan", "产禅阐缠"),
    ("chang", "常长场厂唱畅倡"),
    ("chao", "超潮抄朝炒"),
    ("che", "车撤彻"),
    ("chen", "陈沉晨尘称臣衬"),
    ("cheng", "成程城称承诚乘惩"),
    ("chi", "持池迟吃尺赤齿"),
    ("chong", "重充冲虫崇"),
    ("chou", "抽筹愁臭"),
    ("chu", "出初处除触储楚础"),
    ("chuan", "传穿串川船"),
    ("chuang", "窗创床闯"),
    ("chui", "吹垂锤"),
    ("chun", "春纯唇"),
    ("ci", "词次此磁辞刺瓷"),
    ("cong", "从聪丛"),
    ("cu", "粗促醋"),
    ("cuan", "窜"),
    ("cui", "催脆翠"),
    ("cun", "存村寸"),
    ("cuo", "错措"),
    ("da", "大打达答搭"),
    ("dai", "代带待戴贷袋"),
    ("dan", "单但担弹淡丹蛋"),
    ("dang", "当档党挡荡"),
    ("dao", "到道导倒岛刀盗"),
    ("de", "的得德"),
    ("deng", "等登灯邓"),
    ("di", "地第低底递敌弟滴帝"),
    ("dian", "点电店典垫"),
    ("diao", "调掉吊雕"),
    ("die", "叠跌"),
    ("ding", "定顶订丁钉"),
    ("dong", "动东懂冬董冻洞"),
    ("dou", "都斗豆抖"),
    ("du", "度读独毒渡杜堵"),
    ("duan", "端断段短锻"),
    ("dui", "对队堆兑"),
    ("dun", "顿盾吨"),
    ("duo", "多夺躲朵"),
    ("e", "额恶俄饿"),
    ("en", "恩嗯"),
    ("er", "二而尔耳儿"),
    ("fa", "发法罚乏伐阀"),
    ("fan", "反返翻范繁烦凡泛饭"),
    ("fang", "方放防访房仿芳"),
    ("fei", "非飞费废肥"),
    ("fen", "分份粉奋纷芬"),
    ("feng", "风封峰丰锋奉冯"),
    ("fo", "佛"),
    ("fou", "否"),
    ("fu", "服复付附负符副幅扶福富府父夫"),
    ("ga", "嘎"),
    ("gai", "改概盖该钙"),
    ("gan", "感干甘敢赶杆肝"),
    ("gang", "刚钢纲港岗"),
    ("gao", "高告搞稿膏"),
    ("ge", "个各格隔歌哥割革"),
    ("gei", "给"),
    ("gen", "跟根"),
    ("geng", "更耕梗"),
    ("gong", "工公功共供攻宫贡"),
    ("gou", "构够购沟狗"),
    ("gu", "古固故估股骨谷顾孤鼓"),
    ("gua", "挂瓜刮"),
    ("guai", "怪拐乖"),
    ("guan", "关管观官馆贯冠惯"),
    ("guang", "光广逛"),
    ("gui", "规归轨贵硅桂鬼柜"),
    ("gun", "滚"),
    ("guo", "国过果郭锅"),
    ("ha", "哈"),
    ("hai", "还海害孩"),
    ("han", "汉含寒韩喊汗涵"),
    ("hang", "行航杭"),
    ("hao", "好号毫豪耗浩"),
    ("he", "和合核何河盒贺赫喝"),
    ("hei", "黑"),
    ("hen", "很痕恨狠"),
    ("heng", "横衡恒"),
    ("hong", "红宏洪弘虹轰"),
    ("hou", "后候厚猴"),
    ("hu", "护互户呼胡湖虎忽"),
    ("hua", "化华画话花划滑"),
    ("huai", "怀坏淮"),
    ("huan", "环换缓还欢患幻"),
    ("huang", "黄皇荒慌晃"),
    ("hui", "回会灰汇绘惠慧辉毁恢"),
    ("hun", "混魂婚"),
    ("huo", "活或火获货伙豁"),
    ("ji", "机及基极集记级计技即积击激既季继寄际剂纪挤迹绩吉"),
    ("jia", "加家假价架驾夹佳嘉甲"),
    ("jian", "建件间见检简减键监兼尖坚鉴剪渐健剑"),
    ("jiang", "将讲降江奖姜蒋"),
    ("jiao", "交教较角焦胶脚叫"),
    ("jie", "接节解界结借介阶街捷截戒杰"),
    ("jin", "进金近仅今紧禁尽晋浸"),
    ("jing", "经精京静景警境镜净径竞敬晶"),
    ("jiong", "窘"),
    ("jiu", "就久旧九救究酒纠"),
    ("ju", "具据局句聚居举距拒剧巨俱"),
    ("juan", "卷捐"),
    ("jue", "决绝觉掘角"),
    ("jun", "均军君俊"),
    ("ka", "卡咖"),
    ("kai", "开凯"),
    ("kan", "看刊勘砍"),
    ("kang", "抗康"),
    ("kao", "考靠烤"),
    ("ke", "可科克客课刻颗壳渴"),
    ("ken", "肯恳"),
    ("keng", "坑"),
    ("kong", "空控孔恐"),
    ("kou", "口扣"),
    ("ku", "库苦酷哭"),
    ("kua", "跨夸"),
    ("kuai", "快块会"),
    ("kuan", "宽款"),
    ("kuang", "框况矿狂"),
    ("kui", "亏馈"),
    ("kun", "困昆"),
    ("kuo", "扩括阔"),
    ("la", "拉啦辣"),
    ("lai", "来赖"),
    ("lan", "蓝栏览兰拦懒"),
    ("lang", "浪朗狼廊"),
    ("lao", "老劳牢"),
    ("le", "了乐"),
    ("lei", "类累雷泪"),
    ("leng", "冷"),
    ("li", "力理立利里历例离丽李礼励粒黎"),
    ("lian", "连联练链脸廉"),
    ("liang", "量两亮良梁粮凉"),
    ("liao", "料聊疗辽"),
    ("lie", "列裂烈猎"),
    ("lin", "林临邻琳"),
    ("ling", "令领零灵另龄凌铃"),
    ("liu", "流留刘六柳"),
    ("long", "龙隆笼"),
    ("lou", "楼漏"),
    ("lu", "路录陆鲁露卢炉"),
    ("lv", "率律绿滤旅履铝"),
    ("luan", "乱"),
    ("lue", "略"),
    ("lun", "论轮伦"),
    ("luo", "落逻罗络洛"),
    ("ma", "码马吗妈麻"),
    ("mai", "买麦卖脉迈"),
    ("man", "满慢漫曼"),
    ("mang", "忙盲茫"),
    ("mao", "毛贸冒猫矛"),
    ("me", "么"),
    ("mei", "每美没媒梅妹眉枚"),
    ("men", "门们"),
    ("meng", "梦盟蒙猛"),
    ("mi", "密米迷秘蜜"),
    ("mian", "面免棉眠"),
    ("miao", "描秒苗妙庙"),
    ("mie", "灭"),
    ("min", "民敏闽"),
    ("ming", "明名命鸣铭"),
    ("mo", "模默末摩磨墨莫魔"),
    ("mou", "某谋"),
    ("mu", "目木母幕慕牧"),
    ("na", "那拿纳哪"),
    ("nai", "耐乃奶"),
    ("nan", "南难男"),
    ("nang", "囊"),
    ("nao", "脑闹"),
    ("ne", "呢"),
    ("nei", "内"),
    ("nen", "嫩"),
    ("neng", "能"),
    ("ni", "你拟逆尼泥"),
    ("nian", "年念粘"),
    ("niang", "娘"),
    ("niao", "鸟"),
    ("nie", "捏"),
    ("nin", "您"),
    ("ning", "宁凝"),
    ("niu", "牛纽扭"),
    ("nong", "农浓弄"),
    ("nu", "努怒"),
    ("nv", "女"),
    ("nuan", "暖"),
    ("nuo", "诺挪"),
    ("o", "哦"),
    ("ou", "欧偶"),
    ("pa", "怕爬帕"),
    ("pai", "排派拍牌"),
    ("pan", "判盘攀潘"),
    ("pang", "旁庞"),
    ("pao", "跑泡抛炮"),
    ("pei", "配培赔佩陪"),
    ("pen", "喷盆"),
    ("peng", "朋碰彭膨"),
    ("pi", "批皮匹疲辟"),
    ("pian", "片偏篇骗"),
    ("piao", "票漂"),
    ("pie", "撇"),
    ("pin", "品频拼贫"),
    ("ping", "平屏评凭瓶苹"),
    ("po", "破迫坡婆颇"),
    ("pou", "剖"),
    ("pu", "普铺谱扑朴葡"),
    ("qi", "其起期企器气七启奇齐弃汽棋漆契"),
    ("qia", "恰洽"),
    ("qian", "前千签浅潜迁欠钱铅谦"),
    ("qiang", "强抢墙枪腔"),
    ("qiao", "桥巧敲乔"),
    ("qie", "切且"),
    ("qin", "亲侵勤秦琴"),
    ("qing", "清请轻情青庆倾晴擎"),
    ("qiong", "穷"),
    ("qiu", "求球秋丘"),
    ("qu", "区取去曲趣驱渠趋"),
    ("quan", "全权圈泉劝拳"),
    ("que", "确缺却雀"),
    ("qun", "群"),
    ("ran", "然燃染"),
    ("rang", "让"),
    ("rao", "绕扰"),
    ("re", "热惹"),
    ("ren", "人任认仁忍刃韧"),
    ("reng", "仍扔"),
    ("ri", "日"),
    ("rong", "容融荣溶"),
    ("rou", "柔肉"),
    ("ru", "如入乳儒"),
    ("ruan", "软"),
    ("rui", "锐瑞"),
    ("run", "润闰"),
    ("ruo", "若弱"),
    ("sa", "撒萨"),
    ("sai", "赛塞"),
    ("san", "三散伞"),
    ("sang", "桑丧"),
    ("sao", "扫骚"),
    ("se", "色涩"),
    ("sen", "森"),
    ("sha", "沙杀砂"),
    ("shai", "筛晒"),
    ("shan", "山删善闪陕扇"),
    ("shang", "上商伤尚赏"),
    ("shao", "少烧稍绍"),
    ("she", "设社射涉舍摄蛇"),
    ("shen", "深身神申审甚伸沈肾"),
    ("sheng", "生声升省胜盛圣剩"),
    ("shi", "是时实事使十市世式师示始视试适室识史石失势食释施"),
    ("shou", "手收受首守售授瘦寿"),
    ("shu", "数书输术属树述熟舒署疏鼠"),
    ("shua", "刷"),
    ("shuai", "衰帅甩"),
    ("shuan", "栓"),
    ("shuang", "双爽"),
    ("shui", "水税谁睡"),
    ("shun", "顺瞬"),
    ("shuo", "说硕"),
    ("si", "思四司死私丝似斯寺"),
    ("song", "送松宋颂凇"),
    ("sou", "搜"),
    ("su", "速素诉苏宿塑俗肃"),
    ("suan", "算酸"),
    ("sui", "随碎岁虽穗"),
    ("sun", "损孙"),
    ("suo", "所缩锁索"),
    ("ta", "他她它踏塔拓"),
    ("tai", "台态太泰抬"),
    ("tan", "谈探弹碳坦贪摊叹"),
    ("tang", "唐堂糖汤躺"),
    ("tao", "套讨逃陶涛"),
    ("te", "特"),
    ("teng", "腾疼藤"),
    ("ti", "提体题替梯踢剔"),
    ("tian", "天田添甜填"),
    ("tiao", "条调跳挑"),
    ("tie", "贴铁"),
    ("ting", "听停庭厅挺"),
    ("tong", "同通统痛童铜筒"),
    ("tou", "头投透偷"),
    ("tu", "图土突途涂徒吐兔"),
    ("tuan", "团"),
    ("tui", "推退腿"),
    ("tun", "吞屯"),
    ("tuo", "托脱拖妥拓"),
    ("wa", "挖瓦哇"),
    ("wai", "外歪"),
    ("wan", "完万晚玩弯碗湾"),
    ("wang", "网王望往忘旺汪"),
    ("wei", "为位未维微围委威伟尾味危卫伪违慰"),
    ("wen", "文问稳温闻纹"),
    ("weng", "翁"),
    ("wo", "我握窝卧"),
    ("wu", "无五物务误武舞午屋吴污雾"),
    ("xi", "系息西喜细习析吸希洗戏稀席袭夕溪"),
    ("xia", "下夏狭峡厦吓"),
    ("xian", "现先线限显险县鲜闲献宪弦"),
    ("xiang", "想向项相像详响享箱香乡翔"),
    ("xiao", "小效消校销笑晓肖削"),
    ("xie", "写些协谢斜鞋携泄械谐"),
    ("xin", "新心信薪辛欣芯"),
    ("xing", "行性形星兴型醒姓幸"),
    ("xiong", "兄胸雄熊"),
    ("xiu", "修休秀袖锈"),
    ("xu", "需许序续虚徐蓄绪须"),
    ("xuan", "选宣悬旋玄渲"),
    ("xue", "学雪血削"),
    ("xun", "讯训寻巡循迅"),
    ("ya", "压亚雅牙押鸭"),
    ("yan", "研言演验严沿颜眼延岩烟盐燕宴"),
    ("yang", "样阳养央洋杨扬氧"),
    ("yao", "要药遥邀摇腰咬姚"),
    ("ye", "也业页夜野叶液爷"),
    ("yi", "一以已意义异易移依医艺议遗益译仪亿宜疑亦伊椅"),
    ("yin", "因音引印银隐饮阴"),
    ("ying", "应影营硬英迎赢映"),
    ("yo", "哟"),
    ("yong", "用永拥勇涌"),
    ("you", "有由又优油游友右幼邮诱"),
    ("yu", "与于语预育域余鱼遇雨玉宇羽愈欲誉阈"),
    ("yuan", "元原源远院员圆愿援园袁"),
    ("yue", "月越约阅乐跃岳"),
    ("yun", "运云允韵孕匀"),
    ("za", "杂砸"),
    ("zai", "在再载灾栽"),
    ("zan", "暂赞咱"),
    ("zang", "藏脏葬"),
    ("zao", "造早遭噪燥糟"),
    ("ze", "则责择泽"),
    ("zei", "贼"),
    ("zen", "怎"),
    ("zeng", "增曾赠"),
    ("zha", "扎炸渣"),
    ("zhai", "摘窄债宅"),
    ("zhan", "展战站占粘斩栈"),
    ("zhang", "长张章障掌涨账丈"),
    ("zhao", "找照招召赵兆"),
    ("zhe", "这者折遮哲"),
    ("zhen", "真针镇振震阵诊珍帧"),
    ("zheng", "正政整证争征症郑"),
    ("zhi", "之只知直制指治质至支值职志置止织致智纸枝执址滞"),
    ("zhong", "中重种众终钟忠"),
    ("zhou", "周州洲轴昼"),
    ("zhu", "主注住助著逐筑柱朱珠驻诸"),
    ("zhua", "抓"),
    ("zhuai", "拽"),
    ("zhuan", "转专传撰砖"),
    ("zhuang", "装状撞庄壮"),
    ("zhui", "追坠"),
    ("zhun", "准"),
    ("zhuo", "桌捉着卓"),
    ("zi", "字自资子紫仔姿滋"),
    ("zong", "总宗综纵棕"),
    ("zou", "走奏"),
    ("zu", "组足族祖阻租"),
    ("zuan", "钻"),
    ("zui", "最嘴罪醉"),
    ("zun", "尊遵"),
    ("zuo", "作做左座坐昨"),
];

/// 单字拼音查找表：内置常用字表 + 可选从 `rime-ice` 词典增量扩展（覆盖 8105 规范汉字）。
pub(crate) struct PinyinTable {
    map: HashMap<char, String>,
}

impl Default for PinyinTable {
    fn default() -> Self {
        let mut map = HashMap::with_capacity(2048);
        for &(py, chars) in BUILTIN_PINYIN_GROUPS {
            for ch in chars.chars() {
                map.entry(ch).or_insert_with(|| py.to_string());
            }
        }
        Self { map }
    }
}

impl PinyinTable {
    /// 从 `rime-ice` 已解压的共享目录补全完整单字拼音映射（如 `cn_dicts/8105.dict.yaml`）。
    /// 文件不存在时静默保留内置常用字表，不报错。
    pub(crate) fn load_from_rime_shared_dir(shared_dir: &Path) -> Self {
        let mut table = Self::default();
        let dict_path = shared_dir.join("cn_dicts").join("8105.dict.yaml");
        if let Ok(content) = std::fs::read_to_string(&dict_path) {
            table.ingest_rime_dict(&content);
        }
        table
    }

    pub(crate) fn ingest_rime_dict(&mut self, content: &str) {
        let mut in_body = false;
        let mut best_weight: HashMap<char, u64> = HashMap::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed == "..." {
                in_body = true;
                continue;
            }
            if !in_body || trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut parts = trimmed.split('\t');
            let Some(word) = parts.next() else { continue };
            let Some(code_raw) = parts.next() else { continue };
            let mut chars = word.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                continue;
            };
            if !is_cjk(ch) {
                continue;
            }
            let code: String = code_raw
                .bytes()
                .filter(|b| b.is_ascii_lowercase())
                .map(|b| b as char)
                .collect();
            if code.is_empty() {
                continue;
            }
            let weight = parts
                .next()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(1);
            let prev = best_weight.get(&ch).copied().unwrap_or(0);
            if weight >= prev {
                best_weight.insert(ch, weight);
                self.map.insert(ch, code);
            }
        }
    }

    /// 将中文或中英混合词条转换为规整拼音编码；存在无法映射的生僻汉字时返回 `None`。
    pub(crate) fn encode_term(&self, term: &str) -> Option<String> {
        let mut out = String::new();
        for ch in term.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
            } else if is_cjk(ch) {
                let py = self.map.get(&ch)?;
                out.push_str(py);
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// 提取中文词条的拼音首字母简拼（如「我的邮箱」→ `wdyx`）；含生僻字时返回 `None`。
    pub(crate) fn encode_initials(&self, term: &str) -> Option<String> {
        let mut out = String::new();
        for ch in term.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
            } else if is_cjk(ch) {
                let py = self.map.get(&ch)?;
                if let Some(first) = py.chars().next() {
                    out.push(first);
                }
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// 按逐字音节序列编码（如「方案」→ `["fang", "an"]`，「反感」→ `["fan", "gan"]`），
    /// 避免无分隔拼接带来的跨音节碰撞；存在无法映射的生僻汉字时返回 `None`。
    pub(crate) fn encode_syllables(&self, term: &str) -> Option<Vec<String>> {
        let mut out = Vec::new();
        let mut ascii_buf = String::new();
        for ch in term.chars() {
            if ch.is_ascii_alphanumeric() {
                ascii_buf.push(ch.to_ascii_lowercase());
            } else if is_cjk(ch) {
                if !ascii_buf.is_empty() {
                    out.push(std::mem::take(&mut ascii_buf));
                }
                let py = self.map.get(&ch)?;
                out.push(py.clone());
            }
        }
        if !ascii_buf.is_empty() {
            out.push(ascii_buf);
        }
        (!out.is_empty()).then_some(out)
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

fn is_zh_stopword(word: &str) -> bool {
    ZH_STOPWORDS.contains(&word)
}

fn is_en_stopword(lower: &str) -> bool {
    EN_STOPWORDS.contains(&lower)
}

fn is_high_value_ascii_ident(token: &str) -> bool {
    let len = token.len();
    if !(2..=32).contains(&len) {
        return false;
    }
    if token.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let lower = token.to_ascii_lowercase();
    if is_en_stopword(&lower) {
        return false;
    }
    let has_upper = token.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = token.bytes().any(|b| b.is_ascii_lowercase());
    let has_digit = token.bytes().any(|b| b.is_ascii_digit());
    let has_sep = token.bytes().any(|b| matches!(b, b'_' | b'-'));
    // 驼峰命名（SayIt / useEffect / PostgreSQL）
    if has_upper && has_lower && token.bytes().skip(1).any(|b| b.is_ascii_uppercase()) {
        return true;
    }
    // 首字母大写的专有产品/类名（长度 >= 3，如 Rust / Tauri / Windows）
    if token.as_bytes()[0].is_ascii_uppercase() && has_lower && len >= 3 {
        return true;
    }
    // 全大写缩写（2~8 字符，如 TSF / GPU / IPC / UIA）
    if has_upper && !has_lower && (2..=8).contains(&len) {
        return true;
    }
    // 下划线或连字符标识符（如 screen_context / rime-ice）
    if has_sep && (has_lower || has_upper) && len >= 4 {
        return true;
    }
    // 含数字的产品名或技术标识（如 Qwen3 / Win32 / Direct2D）
    if has_digit && (has_lower || has_upper) && len >= 3 {
        return true;
    }
    false
}

fn is_valid_zh_term(term: &str) -> bool {
    let chars: Vec<char> = term.chars().collect();
    if !(2..=8).contains(&chars.len()) {
        return false;
    }
    if !chars.iter().all(|&c| is_cjk(c)) {
        return false;
    }
    if is_zh_stopword(term) {
        return false;
    }
    // 过滤全相同叠字噪音（如“哈哈哈哈”）
    if chars.iter().all(|&c| c == chars[0]) {
        return false;
    }
    true
}

fn extract_bracketed_zh_terms(text: &str, scores: &mut HashMap<String, i32>) {
    const PAIRS: &[(char, char)] = &[
        ('《', '》'),
        ('「', '」'),
        ('『', '』'),
        ('“', '”'),
        ('【', '】'),
        ('[', ']'),
    ];
    let chars: Vec<char> = text.chars().collect();
    for &(open, close) in PAIRS {
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == open {
                if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == close) {
                    let inner: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                    let trimmed = inner.trim();
                    if is_valid_zh_term(trimmed) {
                        *scores.entry(trimmed.to_string()).or_insert(0) += 60;
                    }
                    i += rel_end + 2;
                    continue;
                }
            }
            i += 1;
        }
    }
}

fn extract_header_and_speaker_terms(text: &str, scores: &mut HashMap<String, i32>) {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // 聊天昵称 / 发言人（“张三：…” 或 “产品经理: …”）
        for sep in ['：', ':'] {
            if let Some((head, _)) = trimmed.split_once(sep) {
                let candidate = head.trim();
                let count = candidate.chars().count();
                if (2..=6).contains(&count)
                    && is_valid_zh_term(candidate)
                    && !matches!(
                        candidate,
                        "应用" | "窗口" | "选中文本" | "当前输入区域" | "光标附近内容"
                            | "当前可见文字" | "当前文档文字" | "窗口可见文字"
                    )
                {
                    *scores.entry(candidate.to_string()).or_insert(0) += 45;
                }
            }
        }
        // 窗口标题里的中文短词
        if let Some(title) = trimmed.strip_prefix("窗口：") {
            for seg in title.split(|c: char| !is_cjk(c)) {
                if is_valid_zh_term(seg) {
                    *scores.entry(seg.to_string()).or_insert(0) += 50;
                }
            }
        }
    }
}

fn extract_zh_ngrams(text: &str, scores: &mut HashMap<String, i32>) {
    let mut freq: HashMap<String, usize> = HashMap::new();
    for seg in text.split(|c: char| !is_cjk(c)) {
        let chars: Vec<char> = seg.chars().collect();
        if chars.len() < 2 {
            continue;
        }
        // 独立短中文词（2~6 字，前后由标点/空格/英文切开）直接给予一次出现记分
        if chars.len() <= 6 && is_valid_zh_term(seg) {
            *scores.entry(seg.to_string()).or_insert(0) += 25;
        }
        let max_n = chars.len().min(4);
        for n in 2..=max_n {
            for win in chars.windows(n) {
                let phrase: String = win.iter().collect();
                if !is_zh_stopword(&phrase) && !win.iter().all(|&c| c == win[0]) {
                    *freq.entry(phrase).or_insert(0) += 1;
                }
            }
        }
    }
    for (phrase, count) in freq {
        if count >= 2 && is_valid_zh_term(&phrase) {
            let bonus = ((count.min(10) as i32) * 15) + (phrase.chars().count() as i32 * 4);
            *scores.entry(phrase).or_insert(0) += bonus;
        }
    }
}

fn extract_ascii_identifiers(text: &str, scores: &mut HashMap<String, i32>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-'))
        {
            i += 1;
        }
        let token = text[start..i].trim_matches(|c| c == '_' || c == '-');
        if is_high_value_ascii_ident(token) {
            let entry = scores.entry(token.to_string()).or_insert(0);
            *entry = (*entry + 30).min(180);
        }
    }
}

/// 从原始或脱敏屏幕文本中抽取高价值专词与英文标识符，并生成 `SessionHotwordEntry`。
/// 内部强制执行一次 `redact_sensitive_text` 兜底，防止敏感信息进入热词词表。
pub(crate) fn extract_hotwords_from_text(
    raw_text: &str,
    pinyin: &PinyinTable,
    max_entries: usize,
) -> Vec<SessionHotwordEntry> {
    if raw_text.trim().is_empty() || max_entries == 0 {
        return Vec::new();
    }
    let sanitized = redact_sensitive_text(raw_text);
    // 去掉脱敏占位符本身，防止 `[已脱敏密钥]` 被当作中文热词提取。
    let cleaned = sanitized
        .replace("[已脱敏密钥]", " ")
        .replace("[已脱敏手机号]", " ")
        .replace("[已脱敏证件号]", " ")
        .replace("[已脱敏卡号]", " ");

    let mut scores: HashMap<String, i32> = HashMap::new();
    extract_bracketed_zh_terms(&cleaned, &mut scores);
    extract_header_and_speaker_terms(&cleaned, &mut scores);
    extract_zh_ngrams(&cleaned, &mut scores);
    extract_ascii_identifiers(&cleaned, &mut scores);

    let mut items: Vec<SessionHotwordEntry> = scores
        .into_iter()
        .filter_map(|(text, weight)| {
            let code = pinyin.encode_term(&text)?;
            if code.len() < 2 {
                return None;
            }
            Some(SessionHotwordEntry { text, code, weight })
        })
        .collect();

    items.sort_by(|a, b| {
        b.weight
            .cmp(&a.weight)
            .then_with(|| a.text.len().cmp(&b.text.len()))
            .then_with(|| a.text.cmp(&b.text))
    });
    items.truncate(max_entries.min(MAX_SCREEN_HOTWORDS));
    items
}

/// 融合全局热词（`customization.rs`）、已确认学习偏好词（`learning.rs`）与屏幕窗口热词。
/// 同词条保留最高权重，保证结果总数受 `MAX_TOTAL_SESSION_HOTWORDS` 上限约束。
pub(crate) fn merge_with_personal_lexicon(
    screen_entries: Vec<SessionHotwordEntry>,
    global_hotwords: &[HotwordEntry],
    learning_rules: &[LearningRule],
    pinyin: &PinyinTable,
) -> Vec<SessionHotwordEntry> {
    let mut best: HashMap<String, SessionHotwordEntry> = HashMap::new();

    let mut upsert = |entry: SessionHotwordEntry| {
        if entry.text.trim().is_empty() || entry.code.len() < 2 {
            return;
        }
        match best.get_mut(&entry.text) {
            Some(existing) if existing.weight >= entry.weight => {}
            Some(existing) => *existing = entry,
            None => {
                best.insert(entry.text.clone(), entry);
            }
        }
    };

    for item in screen_entries {
        upsert(item);
    }

    for hw in global_hotwords {
        let text = hw.text.trim();
        if text.is_empty() || text.chars().count() > 24 {
            continue;
        }
        if let Some(code) = pinyin.encode_term(text) {
            let weight = 120 + hw.weight.clamp(1, 5) * 20;
            upsert(SessionHotwordEntry {
                text: text.to_string(),
                code,
                weight,
            });
        }
    }

    for rule in learning_rules {
        if rule.status != "active" {
            continue;
        }
        let text = rule.after_text.trim();
        let char_len = text.chars().count();
        if !(2..=16).contains(&char_len) {
            continue;
        }
        if let Some(code) = pinyin.encode_term(text) {
            let weight = 110 + (rule.confirmed_count.min(10) as i32) * 10;
            upsert(SessionHotwordEntry {
                text: text.to_string(),
                code,
                weight,
            });
        }
    }

    let mut out: Vec<SessionHotwordEntry> = best.into_values().collect();
    out.sort_by(|a, b| {
        b.weight
            .cmp(&a.weight)
            .then_with(|| a.text.cmp(&b.text))
    });
    out.truncate(MAX_TOTAL_SESSION_HOTWORDS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_chinese_entities_and_code_identifiers_from_screen_text() {
        let pinyin = PinyinTable::default();
        let sample = concat!(
            "应用：Code\n",
            "窗口：说吧架构设计 - Visual Studio Code\n",
            "张明：今天我们先把「雾凇词库」和《星尘引擎》接入 PostgreSQL。\n",
            "李华：收到，我会检查 useEffect 和 screen_context 的延迟，还有 SayIt 与 Win32 接口。\n",
            "备注：星尘引擎在星尘引擎压测中表现稳定。\n",
        );

        let entries = extract_hotwords_from_text(sample, &pinyin, MAX_SCREEN_HOTWORDS);
        let texts: HashSet<&str> = entries.iter().map(|e| e.text.as_str()).collect();

        assert!(texts.contains("星尘引擎"), "应抽取书名号与高频专词：{texts:?}");
        assert!(texts.contains("雾凇词库"), "应抽取中文引号专词：{texts:?}");
        assert!(texts.contains("PostgreSQL"), "应抽取驼峰产品名：{texts:?}");
        assert!(texts.contains("useEffect"), "应抽取驼峰代码标识符：{texts:?}");
        assert!(texts.contains("screen_context"), "应抽取下划线标识符：{texts:?}");
        assert!(texts.contains("SayIt"), "应抽取驼峰品牌词：{texts:?}");
        assert!(texts.contains("Win32"), "应抽取带数字标识符：{texts:?}");
        assert!(texts.contains("张明"), "应抽取聊天发言人昵称：{texts:?}");
        assert!(!texts.contains("我们"), "应过滤中文停用词");
        assert!(!texts.contains("应用"), "应过滤窗口标签停用词");

        let pg = entries.iter().find(|e| e.text == "PostgreSQL").unwrap();
        assert_eq!(pg.code, "postgresql");
        let star = entries.iter().find(|e| e.text == "星尘引擎").unwrap();
        assert_eq!(star.code, "xingchenyinqing");
    }

    #[test]
    fn redacts_sensitive_tokens_and_never_extracts_secrets() {
        let pinyin = PinyinTable::default();
        let raw = concat!(
            "API_KEY=sk-1234567890abcdefghijklmnop\n",
            "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9\n",
            "联系电话 13812345678 身份证 11010119900307123X\n",
            "讨论主题：《云端同步》\n",
        );

        let entries = extract_hotwords_from_text(raw, &pinyin, MAX_SCREEN_HOTWORDS);
        for item in &entries {
            assert!(!item.text.contains("sk-1234"), "不得抽取密钥：{item:?}");
            assert!(!item.text.contains("eyJhbG"), "不得抽取 Bearer token：{item:?}");
            assert!(!item.text.contains("1381234"), "不得抽取手机号：{item:?}");
            assert!(!item.text.contains("已脱敏"), "不得抽取脱敏占位符：{item:?}");
        }
        assert!(entries.iter().any(|e| e.text == "云端同步"));
    }

    #[test]
    fn merges_global_hotwords_and_active_learning_rules_with_screen_terms() {
        let pinyin = PinyinTable::default();
        let screen = vec![SessionHotwordEntry {
            text: "星尘引擎".into(),
            code: "xingchenyinqing".into(),
            weight: 80,
        }];
        let globals = vec![HotwordEntry {
            text: "说吧应用".into(),
            weight: 4,
        }];
        let rules = vec![
            LearningRule {
                id: "r1".into(),
                pair_key: "k1".into(),
                before_text: "声卡".into(),
                after_text: "声码器".into(),
                app_name: String::new(),
                scope: "global".into(),
                origin: "user".into(),
                status: "active".into(),
                evidence_count: 3,
                confirmed_count: 2,
                negative_count: 0,
                last_used_at: None,
                hotword_suggested: false,
            },
            LearningRule {
                id: "r2".into(),
                pair_key: "k2".into(),
                before_text: "旧词".into(),
                after_text: "未确认词".into(),
                app_name: String::new(),
                scope: "global".into(),
                origin: "auto".into(),
                status: "pending".into(),
                evidence_count: 1,
                confirmed_count: 0,
                negative_count: 0,
                last_used_at: None,
                hotword_suggested: false,
            },
        ];

        let merged = merge_with_personal_lexicon(screen, &globals, &rules, &pinyin);
        assert!(merged.iter().any(|e| e.text == "星尘引擎"));
        assert!(merged.iter().any(|e| e.text == "说吧应用" && e.code == "shuobayingyong"));
        assert!(merged.iter().any(|e| e.text == "声码器" && e.code == "shengmaqi"));
        assert!(!merged.iter().any(|e| e.text == "未确认词"));
    }

    #[test]
    fn ingests_rime_single_char_dict_for_rare_characters() {
        let mut pinyin = PinyinTable::default();
        pinyin.ingest_rime_dict("# header\n...\n龘\tda\t10\n犇\tben\t20\n双字\tshuang zi\t99\n");
        assert_eq!(pinyin.encode_term("龘犇").as_deref(), Some("daben"));
    }

    #[test]
    fn builtin_tables_have_no_duplicate_keys_and_map_wei_correctly() {
        let mut seen_py = HashSet::new();
        for &(py, _) in BUILTIN_PINYIN_GROUPS {
            assert!(seen_py.insert(py), "内置拼音表存在重复键：{py}");
        }
        let mut seen_stop = HashSet::new();
        for &word in ZH_STOPWORDS {
            assert!(seen_stop.insert(word), "中文停用词存在重复：{word}");
        }
        let pinyin = PinyinTable::default();
        assert_eq!(pinyin.encode_term("尾部").as_deref(), Some("weibu"));
    }
}
