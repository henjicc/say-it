use super::*;
use crate::{
    application::Preferences,
    engine::cloud::PROVIDERS,
    provider::{CUSTOM_TAB, FIRST},
};

const LOCAL: &str = "local";
const ROW: f32 = 36.;

#[derive(Clone, PartialEq)]
pub(super) struct Source {
    pub key: String,
    pub tab: usize,
    pub name: String,
    pub brand: String,
    ready: Option<bool>,
}

fn pinyin_sort_key(raw_name: &str) -> (u8, u8, String) {
    let stripped = raw_name
        .strip_prefix("专用翻译模型 · ")
        .or_else(|| raw_name.strip_prefix("Dedicated Translation · "))
        .unwrap_or(raw_name)
        .trim();
    let Some(first) = stripped.chars().next() else {
        return (b'~', 2, String::new());
    };
    if first.is_ascii_alphabetic() {
        return (
            first.to_ascii_uppercase() as u8,
            1,
            stripped.to_lowercase(),
        );
    }
    if first.is_ascii_digit() {
        return (b'0', first as u8, stripped.to_lowercase());
    }
    let known = match stripped {
        s if s.starts_with("阿") => Some((b'A', "aliyun")),
        s if s.starts_with("百") | s.starts_with("本") => Some((b'B', "ben")),
        s if s.starts_with("豆") => Some((b'D', "dou")),
        s if s.starts_with("硅") => Some((b'G', "guiji")),
        s if s.starts_with("火") | s.starts_with("华") => Some((b'H', "huoshan")),
        s if s.starts_with("阶") | s.starts_with("京") => Some((b'J', "jie")),
        s if s.starts_with("扣") | s.starts_with("快") => Some((b'K', "kuai")),
        s if s.starts_with("零") => Some((b'L', "ling")),
        s if s.starts_with("魔") | s.starts_with("秘") => Some((b'M', "mo")),
        s if s.starts_with("七") | s.starts_with("千") => Some((b'Q', "qian")),
        s if s.starts_with("商") | s.starts_with("深") => Some((b'S', "shen")),
        s if s.starts_with("天") | s.starts_with("腾") | s.starts_with("通") => Some((b'T', "teng")),
        s if s.starts_with("网") | s.starts_with("文") | s.starts_with("无") => Some((b'W', "wen")),
        s if s.starts_with("小") | s.starts_with("星") | s.starts_with("讯") => Some((b'X', "xiao")),
        s if s.starts_with("月") | s.starts_with("云") => Some((b'Y', "yue")),
        s if s.starts_with("智") | s.starts_with("字") | s.starts_with("自") => Some((b'Z', "zhipu")),
        _ => None,
    };
    if let Some((initial, py)) = known {
        return (initial, 0, format!("{py}:{stripped}"));
    }
    if ('\u{3400}'..='\u{9fff}').contains(&first) {
        #[cfg(windows)]
        let initial = win_pinyin_initial(first).or_else(|| cjk_pinyin_initial(first));
        #[cfg(not(windows))]
        let initial = cjk_pinyin_initial(first);
        return (initial.unwrap_or(b'Z'), 0, stripped.to_owned());
    }
    (b'~', 2, stripped.to_lowercase())
}

/// 跨平台汉字拼音首字母查找表：覆盖全部 3,755 个 GB2312 一级汉字及常用繁体字，
/// 供 macOS 直接排序并在 Windows `CompareStringEx` 失败时兜底。
const CJK_PINYIN_BUCKETS: &[(u8, &str); 23] = &[
    (b'A', "啊阿埃挨哎唉哀皑癌蔼矮艾碍爱隘鞍氨安俺按暗岸胺案肮昂盎凹敖熬翱袄傲奥懊澳愛奧"),
    (b'B', "芭捌扒叭吧笆八疤巴拔跋靶把耙坝霸罢爸白柏百摆佰败拜稗斑班搬扳般颁板版扮拌伴瓣半办绊邦帮梆榜膀绑棒磅蚌镑傍谤苞胞包褒剥薄雹保堡饱宝抱报暴豹鲍爆杯碑悲卑北辈背贝钡倍狈备惫焙被奔苯本笨崩绷甭泵蹦迸逼鼻比鄙笔彼碧蓖蔽毕毙毖币庇痹闭敝弊必辟壁臂避陛鞭边编贬扁便变卞辨辩辫遍标彪膘表鳖憋别瘪彬斌濒滨宾摈兵冰柄丙秉饼炳病并玻菠播拨钵波博勃搏铂箔伯帛舶脖膊渤泊驳捕卜哺补埠不布步簿部怖寶邊編變備賓標"),
    (b'C', "擦猜裁材才财睬踩采彩菜蔡餐参蚕残惭惨灿苍舱仓沧藏操糙槽曹草厕策侧册测层蹭插叉茬茶查碴搽察岔差诧拆柴豺搀掺蝉馋谗缠铲产阐颤昌猖场尝常长偿肠厂敞畅唱倡超抄钞朝嘲潮巢吵炒车扯撤掣彻澈郴臣辰尘晨忱沉陈趁衬撑称城橙成呈乘程惩澄诚承逞骋秤吃痴持匙池迟弛驰耻齿侈尺赤翅斥炽充冲虫崇宠抽酬畴踌稠愁筹仇绸瞅丑臭初出橱厨躇锄雏滁除楚础储矗搐触处揣川穿椽传船喘串疮窗幢床闯创吹炊捶锤垂春椿醇唇淳纯蠢戳绰疵茨磁雌辞慈瓷词此刺赐次聪葱囱匆从丛凑粗醋簇促蹿篡窜摧崔催脆瘁粹淬翠村存寸磋撮搓措挫错測層參倉蒼產長場暢車誠衝傳創純詞辭聰從叢錯"),
    (b'D', "搭达答瘩打大呆歹傣戴带殆代贷袋待逮怠耽担丹单郸掸胆旦氮但惮淡诞弹蛋当挡党荡档刀捣蹈倒岛祷导到稻悼道盗德得的蹬灯登等瞪凳邓堤低滴迪敌笛狄涤翟嫡抵底地蒂第帝弟递缔颠掂滇碘点典靛垫电佃甸店惦奠淀殿碉叼雕凋刁掉吊钓调跌爹碟蝶迭谍叠丁盯叮钉顶鼎锭定订丢东冬董懂动栋侗恫冻洞兜抖斗陡豆逗痘都督毒犊独读堵睹赌杜镀肚度渡妒端短锻段断缎堆兑队对墩吨蹲敦顿囤钝盾遁掇哆多夺垛躲朵跺舵剁惰堕達帶單當黨島導燈敵遞點電調頂訂動棟鬥獨讀斷鍛隊對頓奪"),
    (b'E', "蛾峨鹅俄额讹娥恶厄扼遏鄂饿恩而儿耳尔饵洱二贰鵝額惡兒爾貳"),
    (b'F', "发罚筏伐乏阀法珐藩帆番翻樊矾钒繁凡烦反返范贩犯饭泛坊芳方肪房防妨仿访纺放菲非啡飞肥匪诽吠肺废沸费芬酚吩氛分纷坟焚汾粉奋份忿愤粪丰封枫蜂峰锋风疯烽逢冯缝讽奉凤佛否夫敷肤孵扶拂辐幅氟符伏俘服浮涪福袱弗甫抚辅俯釜斧脯腑府腐赴副覆赋复傅付阜父腹负富讣附妇缚咐發煩範飯訪飛費廢紛奮豐風楓瘋鋒鳳膚輔撫賦負婦復"),
    (b'G', "噶嘎该改概钙盖溉干甘杆柑竿肝赶感秆敢赣冈刚钢缸肛纲岗港杠篙皋高膏羔糕搞镐稿告哥歌搁戈鸽胳疙割革葛格蛤阁隔铬个各给根跟耕更庚羹埂耿梗工攻功恭龚供躬公宫弓巩汞拱贡共钩勾沟苟狗垢构购够辜菇咕箍估沽孤姑鼓古蛊骨谷股故顾固雇刮瓜剐寡挂褂乖拐怪棺关官冠观管馆罐惯灌贯光广逛瑰规圭硅归龟闺轨鬼诡癸桂柜跪贵刽辊滚棍锅郭国果裹过蓋趕剛綱鋼閣個給構購穀顧關觀館貫慣廣歸龜規軌貴滾鍋國過"),
    (b'H', "哈骸孩海氦亥害骇酣憨邯韩含涵寒函喊罕翰撼捍旱憾悍焊汗汉夯杭航壕嚎豪毫郝好耗号浩呵喝荷菏核禾和何合盒貉阂河涸赫褐鹤贺嘿黑痕很狠恨哼亨横衡恒轰哄烘虹鸿洪宏弘红喉侯猴吼厚候后呼乎忽瑚壶葫胡蝴狐糊湖弧虎唬护互沪户花哗华猾滑画划化话槐徊怀淮坏欢环桓还缓换患唤痪豢焕涣宦幻荒慌黄磺蝗簧皇凰惶煌晃幌恍谎灰挥辉徽恢蛔回毁悔慧卉惠晦贿秽会烩汇讳诲绘荤昏婚魂浑混豁活伙火获或惑霍货祸韓漢號賀鶴恆橫紅鴻護戶華劃話畫懷壞歡環還緩換喚煥黃揮輝毀匯會繪貨獲"),
    (b'J', "击圾基机畸稽积箕肌饥迹激讥鸡姬绩缉吉极棘辑籍集及急疾汲即嫉级挤几脊己蓟技冀季伎祭剂悸济寄寂计记既忌际妓继纪嘉枷夹佳家加荚颊贾甲钾假稼价架驾嫁歼监坚尖笺间煎兼肩艰奸缄茧检柬碱硷拣捡简俭剪减荐槛鉴践贱见键箭件健舰剑饯渐溅涧建僵姜将浆江疆蒋桨奖讲匠酱降蕉椒礁焦胶交郊浇骄娇嚼搅铰矫侥脚狡角饺缴绞剿教酵轿较叫窖揭接皆秸街阶截劫节桔杰捷睫竭洁结解姐戒藉芥界借介疥诫届巾筋斤金今津襟紧锦仅谨进靳晋禁近烬浸尽劲荆兢茎睛晶鲸京惊精粳经井警景颈静境敬镜径痉靖竟竞净炯窘揪究纠玖韭久灸九酒厩救旧臼舅咎就疚鞠拘狙疽居驹菊局咀矩举沮聚拒据巨具距踞锯俱句惧炬剧捐鹃娟倦眷卷绢撅攫抉掘倔爵觉决诀绝均菌钧军君峻俊竣浚郡骏機積雞跡績極級幾擠計記紀際劑繼價駕堅間監簡減檢見劍艦漸踐鑑鍵將講獎醬嬌驕膠腳較覺階節傑潔結屆僅緊錦謹盡勁進晉經驚鯨淨徑競靜鏡糾舊舉劇據決絕軍駿"),
    (b'K', "喀咖卡咯开揩楷凯慨刊堪勘坎砍看康慷糠扛抗亢炕考拷烤靠坷苛柯棵磕颗科壳咳可渴克刻客课肯啃垦恳坑吭空恐孔控抠口扣寇枯哭窟苦酷库裤夸垮挎跨胯块筷侩快宽款匡筐狂框矿眶旷况亏盔岿窥葵奎魁傀馈愧溃坤昆捆困括扩廓阔開凱顆殼課庫誇塊寬礦況虧饋擴闊"),
    (b'L', "垃拉喇蜡腊辣啦莱来赖蓝婪栏拦篮阑兰澜谰揽览懒缆烂滥琅榔狼廊郎朗浪捞劳牢老佬姥酪烙涝勒乐雷镭蕾磊累儡垒擂肋类泪棱楞冷厘梨犁黎篱狸离漓理李里鲤礼莉荔吏栗丽厉励砾历利傈例俐痢立粒沥隶力璃哩俩联莲连镰廉怜涟帘敛脸链恋炼练粮凉梁粱良两辆量晾亮谅撩聊僚疗燎寥辽潦了撂镣廖料列裂烈劣猎琳林磷霖临邻鳞淋凛赁吝拎玲菱零龄铃伶羚凌灵陵岭领另令溜琉榴硫馏留刘瘤流柳六龙聋咙笼窿隆垄拢陇楼娄搂篓漏陋芦卢颅庐炉掳卤虏鲁麓碌露路赂鹿潞禄录陆戮驴吕铝侣旅履屡缕虑氯律率滤绿峦挛孪滦卵乱掠略抡轮伦仑沦纶论萝螺罗逻锣箩骡裸落洛骆络來賴蘭攔欄藍覽懶爛勞樂類淚離禮裡歷厲麗勵聯連蓮臉練煉戀鏈涼糧兩諒輛遼療獵鄰臨靈鈴齡領嶺劉龍籠樓盧爐魯陸錄祿濾綠鋁慮倫論輪羅邏絡駱"),
    (b'M', "妈麻玛码蚂马骂嘛吗埋买麦卖迈脉瞒馒蛮满蔓曼慢漫谩芒茫盲氓忙莽猫茅锚毛矛铆卯茂冒帽貌贸么玫枚梅酶霉煤没眉媒镁每美昧寐妹媚门闷们萌蒙檬盟锰猛梦孟眯醚靡糜迷谜弥米秘觅泌蜜密幂棉眠绵冕免勉娩缅面苗描瞄藐秒渺庙妙蔑灭民抿皿敏悯闽明螟鸣铭名命谬摸摹蘑模膜磨摩魔抹末莫墨默沫漠寞陌谋牟某拇牡亩姆母墓暮幕募慕木目睦牧穆媽瑪馬碼罵嗎買邁麥賣脈蠻滿貓貿麼沒門悶們夢謎彌祕綿緬廟滅銘鳴謀"),
    (b'N', "拿哪呐钠那娜纳氖乃奶耐奈南男难囊挠脑恼闹淖呢馁内嫩能妮霓倪泥尼拟你匿腻逆溺蔫拈年碾撵捻念娘酿鸟尿捏聂孽啮镊镍涅您柠狞凝宁拧泞牛扭钮纽脓浓农弄奴努怒女暖虐疟挪懦糯诺納難腦惱鬧內擬釀鳥寧檸紐農濃諾"),
    (b'O', "哦欧鸥殴藕呕偶沤歐"),
    (b'P', "啪趴爬帕怕琶拍排牌徘湃派攀潘盘磐盼畔判叛乓庞旁耪胖抛咆刨炮袍跑泡呸胚培裴赔陪配佩沛喷盆砰抨烹澎彭蓬棚硼篷膨朋鹏捧碰坯砒霹批披劈琵毗啤脾疲皮匹痞僻屁譬篇偏片骗飘漂瓢票撇瞥拼频贫品聘乒坪苹萍平凭瓶评屏坡泼颇婆破魄迫粕剖扑铺仆莆葡菩蒲埔朴圃普浦谱曝瀑盤龐拋賠噴鵬騙飄貧頻評憑蘋潑頗撲鋪樸譜"),
    (b'Q', "期欺栖戚妻七凄漆柒沏其棋奇歧畦崎脐齐旗祈祁骑起岂乞企启契砌器气迄弃汽泣讫掐恰洽牵扦钎铅千迁签仟谦乾黔钱钳前潜遣浅谴堑嵌欠歉枪呛腔羌墙蔷强抢橇锹敲悄桥瞧乔侨巧鞘撬翘峭俏窍切茄且怯窃钦侵亲秦琴勤芹擒禽寝沁青轻氢倾卿清擎晴氰情顷请庆琼穷秋丘邱球求囚酋泅趋区蛆曲躯屈驱渠取娶龋趣去圈颧权醛泉全痊拳犬券劝缺炔瘸却鹊榷确雀裙群齊騎啟氣棄遷牽鉛謙簽錢潛淺槍強牆搶喬僑橋竅竊親欽輕氫傾請慶窮瓊區驅軀趨權勸卻確鵲"),
    (b'R', "然燃冉染瓤壤攘嚷让饶扰绕惹热壬仁人忍韧任认刃妊纫扔仍日戎茸蓉荣融熔溶容绒冗揉柔肉茹蠕儒孺如辱乳汝入褥软阮蕊瑞锐闰润若弱讓饒擾繞熱認韌絨榮軟銳潤"),
    (b'S', "撒洒萨腮鳃塞赛三叁伞散桑嗓丧搔骚扫嫂瑟色涩森僧莎砂杀刹沙纱傻啥煞筛晒珊苫杉山删煽衫闪陕擅赡膳善汕扇缮墒伤商赏晌上尚裳梢捎稍烧芍勺韶少哨邵绍奢赊蛇舌舍赦摄射慑涉社设砷申呻伸身深娠绅神沈审婶甚肾慎渗声生甥牲升绳省盛剩胜圣师失狮施湿诗尸虱十石拾时什食蚀实识史矢使屎驶始式示士世柿事拭誓逝势是嗜噬适仕侍释饰氏市恃室视试收手首守寿授售受瘦兽蔬枢梳殊抒输叔舒淑疏书赎孰熟薯暑曙署蜀黍鼠属术述树束戍竖墅庶数漱恕刷耍摔衰甩帅栓拴霜双爽谁水睡税吮瞬顺舜说硕朔烁斯撕嘶思私司丝死肆寺嗣四伺似饲巳松耸怂颂送宋讼诵搜艘擞嗽苏酥俗素速粟僳塑溯宿诉肃酸蒜算虽隋随绥髓碎岁穗遂隧祟孙损笋蓑梭唆缩琐索锁所薩賽喪掃殺紗篩曬刪閃陝傷賞燒設攝紳審腎滲聲勝繩聖師詩獅濕時識實駛勢視試飾適釋壽獸書樞輸屬術樹數帥雙誰稅順說碩爍絲飼聳頌誦蘇訴肅雖隨歲孫損縮瑣鎖"),
    (b'T', "塌他它她塔獭挞蹋踏胎苔抬台泰酞太态汰坍摊贪瘫滩坛檀痰潭谭谈坦毯袒碳探叹炭汤塘搪堂棠膛唐糖倘躺淌趟烫掏涛滔绦萄桃逃淘陶讨套特藤腾疼誊梯剔踢锑提题蹄啼体替嚏惕涕剃屉天添填田甜恬舔腆挑条迢眺跳贴铁帖厅听烃汀廷停亭庭挺艇通桐酮瞳同铜彤童桶捅筒统痛偷投头透凸秃突图徒途涂屠土吐兔湍团推颓腿蜕褪退吞屯臀拖托脱鸵陀驮驼椭妥拓唾臺態貪攤灘壇談譚嘆湯燙濤討騰題體條貼鐵廳聽銅統頭禿圖塗團頹蛻脫駝橢"),
    (b'W', "挖哇蛙洼娃瓦袜歪外豌弯湾玩顽丸烷完碗挽晚皖惋宛婉万腕汪王亡枉网往旺望忘妄威巍微危韦违桅围唯惟为潍维苇萎委伟伪尾纬未蔚味畏胃喂魏位渭谓尉慰卫瘟温蚊文闻纹吻稳紊问嗡翁瓮挝蜗涡窝我斡卧握沃巫呜钨乌污诬屋无芜梧吾吴毋武五捂午舞伍侮坞戊雾晤物勿务悟误窪襪彎灣頑萬網韋違圍維偉偽緯衛溫紋聞穩問窩蝸臥烏嗚誣無吳塢務誤霧"),
    (b'X', "昔熙析西硒矽晰嘻吸锡牺稀息希悉膝夕惜熄烯溪汐犀檄袭席习媳喜铣洗系隙戏细瞎虾匣霞辖暇峡侠狭下厦夏吓掀锨先仙鲜纤咸贤衔舷闲涎弦嫌显险现献县腺馅羡宪陷限线相厢镶香箱襄湘乡翔祥详想响享项巷橡像向象萧硝霄削哮嚣销消宵淆晓小孝校肖啸笑效楔些歇蝎鞋协挟携邪斜胁谐写械卸蟹懈泄泻谢屑薪芯锌欣辛新忻心信衅星腥猩惺兴刑型形邢行醒幸杏性姓兄凶胸匈汹雄熊休修羞朽嗅锈秀袖绣墟戌需虚嘘须徐许蓄酗叙旭序畜恤絮婿绪续轩喧宣悬旋玄选癣眩绚靴薛学穴雪血勋熏循旬询寻驯巡殉汛训讯逊迅纖錫習襲戲係細蝦俠峽狹轄嚇廈鮮閒賢鹹銜顯險縣現線憲餡羨獻鄉廂鑲詳響項銷蕭曉嘯協脅諧攜寫洩瀉謝興繡鏽須虛許敘緒續軒懸選學勳薰尋詢訊訓遜"),
    (b'Y', "压押鸦鸭呀丫芽牙蚜崖衙涯雅哑亚讶焉咽阉烟淹盐严研蜒岩延言颜阎炎沿奄掩眼衍演艳堰燕厌砚雁唁彦焰宴谚验殃央鸯秧杨扬佯疡羊洋阳氧仰痒养样漾邀腰妖瑶摇尧遥窑谣姚咬舀药要耀椰噎耶爷野冶也页掖业叶曳腋夜液一壹医揖铱依伊衣颐夷遗移仪胰疑沂宜姨彝椅蚁倚已乙矣以艺抑易邑屹亿役臆逸肄疫亦裔意毅忆义益溢诣议谊译异翼翌绎茵荫因殷音阴姻吟银淫寅饮尹引隐印英樱婴鹰应缨莹萤营荧蝇迎赢盈影颖硬映哟拥佣臃痈庸雍踊蛹咏泳涌永恿勇用幽优悠忧尤由邮铀犹油游酉有友右佑釉诱又幼迂淤于盂榆虞愚舆余俞逾鱼愉渝渔隅予娱雨与屿禹宇语羽玉域芋郁吁遇喻峪御愈欲狱育誉浴寓裕预豫驭鸳渊冤元垣袁原援辕园员圆猿源缘远苑愿怨院曰约越跃钥岳粤月悦阅耘云郧匀陨允运蕴酝晕韵孕壓鴉鴨啞亞訝煙嚴鹽閻顏厭彥硯艷驗諺揚陽楊養樣堯遙窯謠搖藥爺業葉頁醫儀遺蟻義億憶藝議異詣驛誼陰銀飲隱應嬰鷹櫻瑩螢營蠅贏穎擁傭詠湧郵猶誘於魚娛漁輿與嶼鬱獄預譽淵鴛園員圓緣遠願約悅閱躍粵暈雲勻隕運蘊醞韻"),
    (b'Z', "匝砸杂栽哉灾宰载再在咱攒暂赞赃脏葬遭糟凿藻枣早澡蚤躁噪造皂灶燥责择则泽贼怎增憎曾赠扎喳渣札轧铡闸眨栅榨咋乍炸诈摘斋宅窄债寨瞻毡詹粘沾盏斩辗崭展蘸栈占战站湛绽樟章彰漳张掌涨杖丈帐账仗胀瘴障招昭找沼赵照罩兆肇召遮折哲蛰辙者锗蔗这浙珍斟真甄砧臻贞针侦枕疹诊震振镇阵蒸挣睁征狰争怔整拯正政帧症郑证芝枝支吱蜘知肢脂汁之织职直植殖执值侄址指止趾只旨纸志挚掷至致置帜峙制智秩稚质炙痔滞治窒中盅忠钟衷终种肿重仲众舟周州洲诌粥轴肘帚咒皱宙昼骤珠株蛛朱猪诸诛逐竹烛煮拄瞩嘱主著柱助蛀贮铸筑住注祝驻抓爪拽专砖转撰赚篆桩庄装妆撞壮状椎锥追赘坠缀谆准捉拙卓桌琢茁酌啄着灼浊兹咨资姿滋淄孜紫仔籽滓子自渍字鬃棕踪宗综总纵邹走奏揍租足卒族祖诅阻组钻纂嘴醉最罪尊遵昨左佐柞做作坐座雜災載攢暫贊髒鑿棗則擇澤責賊贈軋閘詐柵齋債氈斬盞嶄戰棧綻張漲帳賬脹趙轍這幀針偵診陣鎮爭徵掙睜證鄭織執職紙質滯擲幟終鐘腫種眾軸皺晝驟誅諸豬燭囑矚駐貯鑄築專磚轉賺裝妝莊樁壯狀錐墜綴準濁茲資漬綜蹤總縱鄒詛組鑽"),
];

fn cjk_pinyin_initial(ch: char) -> Option<u8> {
    if !('\u{3400}'..='\u{9fff}').contains(&ch) {
        return None;
    }
    CJK_PINYIN_BUCKETS
        .iter()
        .find_map(|&(initial, chars)| chars.contains(ch).then_some(initial))
}

#[cfg(windows)]
fn win_pinyin_initial(ch: char) -> Option<u8> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CompareStringEx(
            locale_name: *const u16,
            cmp_flags: u32,
            string1: *const u16,
            cch_count1: i32,
            string2: *const u16,
            cch_count2: i32,
            version_information: *const core::ffi::c_void,
            reserved: *const core::ffi::c_void,
            lparam: isize,
        ) -> i32;
    }
    const CSTR_EQUAL: i32 = 2;
    const CSTR_GREATER_THAN: i32 = 3;
    // "zh-CN_pronnl\0" UTF-16
    const LOCALE: &[u16] = &[
        b'z' as u16, b'h' as u16, b'-' as u16, b'C' as u16, b'N' as u16,
        b'_' as u16, b'p' as u16, b'r' as u16, b'o' as u16, b'n' as u16,
        b'n' as u16, b'l' as u16, 0,
    ];
    const BOUNDARIES: &[(u8, u16)] = &[
        (b'A', '阿' as u16),
        (b'B', '八' as u16),
        (b'C', '擦' as u16),
        (b'D', '哒' as u16),
        (b'E', '妸' as u16),
        (b'F', '发' as u16),
        (b'G', '旮' as u16),
        (b'H', '哈' as u16),
        (b'J', '击' as u16),
        (b'K', '咔' as u16),
        (b'L', '拉' as u16),
        (b'M', '妈' as u16),
        (b'N', '拿' as u16),
        (b'O', '哦' as u16),
        (b'P', '趴' as u16),
        (b'Q', '七' as u16),
        (b'R', '然' as u16),
        (b'S', '仨' as u16),
        (b'T', '他' as u16),
        (b'W', '挖' as u16),
        (b'X', '夕' as u16),
        (b'Y', '丫' as u16),
        (b'Z', '匝' as u16),
    ];
    let target = [ch as u16];
    for &(letter, boundary) in BOUNDARIES.iter().rev() {
        let bound = [boundary];
        let cmp = unsafe {
            CompareStringEx(
                LOCALE.as_ptr(),
                0,
                target.as_ptr(),
                1,
                bound.as_ptr(),
                1,
                core::ptr::null(),
                core::ptr::null(),
                0,
            )
        };
        if cmp == 0 {
            return None;
        }
        if cmp == CSTR_GREATER_THAN || cmp == CSTR_EQUAL {
            return Some(letter);
        }
    }
    Some(b'A')
}

// 来源顺序按稳定 ID 保存，增删服务或切换语言都不能改变路由 ID。
fn rank(order: &[String], key: &str, name: &str) -> (usize, (u8, u8, String), String) {
    if let Some(i) = order.iter().position(|saved| saved == key) {
        return (i + 1, (0, 0, String::new()), String::new());
    }
    if key == LOCAL {
        return (0, (0, 0, String::new()), String::new());
    }
    let title = crate::i18n::t(name);
    (usize::MAX, pinyin_sort_key(title.as_ref()), key.to_owned())
}

pub(crate) const OTHER_TAB: usize = usize::MAX - 1;

pub(super) fn picker_sources(p: &Preferences) -> Vec<Source> {
    let fixed = |tab: usize, name: &str| Source {
        key: String::new(),
        tab,
        name: name.into(),
        brand: String::new(),
        ready: None,
    };
    let mut rows = vec![fixed(0, "全部"), fixed(usize::MAX, "默认")];
    rows.extend(sources(p, 0).into_iter().map(|mut src| {
        if src.tab == 1 {
            src.name = "本地".into();
        }
        src
    }));
    rows.push(fixed(OTHER_TAB, "其他"));
    rows.push(fixed(crate::plugins::TAB, "插件"));
    rows
}

fn sources(p: &Preferences, _selected: usize) -> Vec<Source> {
    let mut rows = vec![Source {
        key: LOCAL.into(),
        tab: 1,
        name: "本地模型".into(),
        brand: LOCAL.into(),
        ready: None,
    }];
    for (index, (key, name)) in PROVIDERS.into_iter().enumerate() {
        let ready = p.asr_keys.contains(key)
            || (key == "volcengine" && p.asr_keys.contains("volcengine:arkApiKey"));
        let tab = FIRST + index;
        // 默认仅预置前 4 家（百炼/硅基流动/Groq/火山引擎），其余 5 家仅在已配置密钥/模型且未被显式移除时展示（对齐主分支）。
        let optional_configured = ready
            || p.provider_models.get(key).is_some_and(|v| !v.is_empty())
            || p.provider_config.contains_key(key);
        let hidden = index >= 4
            && (!optional_configured || p.hidden_builtin_providers.iter().any(|h| h == key));
        if !hidden {
            rows.push(Source {
                key: key.into(),
                tab,
                name: name.into(),
                brand: key.into(),
                ready: Some(ready),
            });
        }
    }
    rows.extend(p.custom_providers.iter().map(|cp| Source {
        key: cp.id.clone(),
        tab: CUSTOM_TAB,
        name: cp.display_name.clone(),
        brand: cp.kind.clone(),
        ready: Some(p.provider_llm_ready(&cp.id)),
    }));
    // 独立 JS 插件（未通过 credential_provider 合并到内置供应商的）直接列在左侧模型来源中（对齐主分支）。
    for ext in &p.extensions {
        if ext.credential_provider.is_some() {
            continue;
        }
        let name = if !ext.display_name.trim().is_empty() {
            ext.display_name.clone()
        } else {
            ext.provider.clone()
        };
        let ready = ext.all_keys_saved(&p.asr_keys);
        rows.push(Source {
            key: format!("plugin:{}", ext.id),
            tab: crate::plugins::TAB,
            name,
            brand: format!("plugin:{}", ext.id),
            ready: Some(ready),
        });
    }
    rows.sort_by_cached_key(|src| rank(&p.model_source_order, &src.key, &src.name));
    rows
}

fn reorder(order: &mut Vec<String>, visible: &[Source], from: usize, gap: usize) {
    let mut next: Vec<_> = visible.iter().map(|row| row.key.clone()).collect();
    let key = next.remove(from);
    next.insert(if gap > from { gap - 1 } else { gap }, key);
    // 暂时隐藏的服务保留相对顺序，重新启用时能找回。
    order.retain(|key| !next.contains(key));
    next.append(order);
    *order = next;
}

pub(super) fn rank_tab(s: Studio, tab: usize) -> usize {
    match tab {
        0 => 0,
        2 => usize::MAX - 2,
        crate::plugins::TAB => usize::MAX - 1,
        3 => usize::MAX,
        _ => s.prefs.with_untracked(|p| {
            let custom = s.active_custom_provider.get_untracked();
            sources(p, tab)
                .iter()
                .position(|src| {
                    src.tab == tab
                        && (tab != CUSTOM_TAB || custom.as_deref() == Some(src.key.as_str()))
                })
                .unwrap_or(0)
                + 1
        }),
    }
}

pub(super) fn list(s: Studio, open: Signal<bool>) -> View {
    let t = theme();
    let rows = computed(move || s.prefs.with(|p| sources(p, s.tab.get())));
    view()
        .child(
            view()
                .flex_row()
                .mt(px(8.))
                .px(px(10.))
                .items_center()
                .justify_between()
                .child(line("模型来源", 12., t.faint))
                .child(tool(
                    "添加大模型服务",
                    "M12 5v14M5 12h14",
                    move || {
                        open.set(false);
                        s.modal.set(Some((Page::Models, 0)));
                    },
                )),
        )
        .child(dynamic(move || {
            let items = rows.get();
            let count = items.len();
            let dragging = signal(None::<(usize, usize)>);
            view().children(items.into_iter().enumerate().map(move |(index, src)| {
                let tab = src.tab;
                let marker = move |gap| {
                    when(
                        move || dragging.get().is_some_and(|(_, target)| target == gap),
                        move || {
                            view()
                                .absolute()
                                .top(px(if gap == index { -1. } else { ROW - 1. }))
                                .left(px(8.))
                                .right(px(8.))
                                .h(px(2.))
                                .rounded_full()
                                .bg(rgb(t.accent))
                                .pointer_events(PointerEvents::None)
                        },
                    )
                };
                view()
                    .relative()
                    .claim_touches(TouchClaim::on_move().ask(|request: &ClaimRequest| {
                        if request.event.gesture.delta.y.0.abs() >= 4. {
                            request.claim();
                        }
                    }))
                    .on_responder_grant(move |_: &ResponderEvent| {
                        dragging.set(Some((index, index)))
                    })
                    .on_responder_move(move |event: &ResponderEvent| {
                        let gap = ((event.location.y.0 / ROW).round() as isize + index as isize)
                            .clamp(0, count as isize);
                        dragging.set(Some((index, gap as usize)));
                    })
                    .on_responder_terminate(move |_: &ResponderEvent| dragging.set(None))
                    .on_responder_release(move |_: &ResponderEvent| {
                        let current = dragging.get_untracked();
                        dragging.set(None);
                        if let Some((from, gap)) = current
                            && gap != from
                            && gap != from + 1
                        {
                            let visible = rows.get_untracked();
                            s.prefs.update(|p| {
                                reorder(&mut p.model_source_order, &visible, from, gap)
                            });
                        }
                    })
                    .child(dynamic(move || {
                        let is_plugin_row = tab == crate::plugins::TAB && src.key.starts_with("plugin:");
                        let selected = s.tab.get() == tab
                            && if tab == CUSTOM_TAB || is_plugin_row {
                                s.active_custom_provider.get().as_deref()
                                    == Some(src.key.as_str())
                            } else {
                                true
                            };
                        let key = src.key.clone();
                        let graphic = crate::provider::brand(&src.brand, 15.);
                        workspace::node(&src.name, selected, graphic, move || {
                            if tab == CUSTOM_TAB || is_plugin_row {
                                s.active_custom_provider.set(Some(key.clone()));
                            }
                            open.set(false);
                            workspace::select_tab(s, tab);
                        })
                        .opacity(move || {
                            if dragging.get().is_some_and(|(i, _)| i == index) {
                                0.45_f32
                            } else {
                                1.
                            }
                        })
                        .when_some(src.ready, |v, ready| {
                            v.child(view().flex_1()).child(
                                view()
                                    .size(px(8.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(if ready { t.success } else { t.faint }))
                                    .when(ready, |v| v.bg(rgb(t.success))),
                            )
                        })
                    }))
                    .child(marker(index))
                    .when(index + 1 == count, |v| v.child(marker(count)))
            }))
        }))
}

#[test]
fn dragged_source_order_preserves_hidden_providers_and_picker_ids() {
    let mut p = Preferences::default();
    p.hidden_builtin_providers.push("llm-deepseek".into());
    let items = sources(&p, 0);
    let index = items.iter().position(|s| s.key == "bailian").unwrap();
    p.model_source_order = vec!["llm-deepseek".into()];
    reorder(&mut p.model_source_order, &items, index, 0);
    assert_eq!(p.model_source_order.last().unwrap(), "llm-deepseek");
    assert_eq!(sources(&p, 0)[0].tab, FIRST);
    let menu = picker_sources(&p);
    assert_eq!(
        [menu[0].tab, menu[1].tab, menu[2].tab, menu[3].tab],
        [0, usize::MAX, FIRST, 1]
    );
}

#[test]
fn cjk_pinyin_initial_covers_all_initials_and_traditional_variants() {
    let cases = [
        ('阿', b'A'),
        ('百', b'B'),
        ('长', b'C'),
        ('豆', b'D'),
        ('鹅', b'E'),
        ('飞', b'F'),
        ('硅', b'G'),
        ('火', b'H'),
        ('阶', b'J'),
        ('快', b'K'),
        ('零', b'L'),
        ('魔', b'M'),
        ('南', b'N'),
        ('欧', b'O'),
        ('盘', b'P'),
        ('千', b'Q'),
        ('润', b'R'),
        ('商', b'S'),
        ('腾', b'T'),
        ('网', b'W'),
        ('小', b'X'),
        ('月', b'Y'),
        ('智', b'Z'),
        // 常用繁体字
        ('愛', b'A'),
        ('華', b'H'),
        ('階', b'J'),
        ('騰', b'T'),
        ('網', b'W'),
        ('無', b'W'),
        ('訊', b'X'),
        ('雲', b'Y'),
    ];
    for (ch, expected) in cases {
        assert_eq!(
            cjk_pinyin_initial(ch),
            Some(expected),
            "汉字 `{ch}` 应映射到拼音首字母 `{}`",
            expected as char
        );
    }
    assert_eq!(cjk_pinyin_initial('A'), None);
    assert_eq!(cjk_pinyin_initial('0'), None);

    // 校验 23 组拼音桶互不重复，避免同一汉字落入多个首字母分组。
    let mut seen = std::collections::HashSet::new();
    for &(letter, chars) in CJK_PINYIN_BUCKETS {
        for ch in chars.chars() {
            assert!(
                seen.insert(ch),
                "拼音首字母表包含重复汉字 `{ch}`（位于 `{}` 组）",
                letter as char
            );
        }
    }
}

#[test]
fn pinyin_sort_key_orders_chinese_and_ascii_sources_cross_platform() {
    let mut names = vec![
        "智谱 AI",
        "专用翻译模型 · 腾讯混元",
        "盘古大模型",
        "DeepSeek",
        "火山引擎",
        "润泽智算",
        "飞书智能",
        "阿里云百炼",
        "创思智算",
        "欧拉引擎",
        "南极星",
        "硅基流动",
    ];
    names.sort_by_key(|name| pinyin_sort_key(name));
    assert_eq!(
        names,
        vec![
            "阿里云百炼",
            "创思智算",
            "DeepSeek",
            "飞书智能",
            "硅基流动",
            "火山引擎",
            "南极星",
            "欧拉引擎",
            "盘古大模型",
            "润泽智算",
            "专用翻译模型 · 腾讯混元",
            "智谱 AI",
        ]
    );
}
