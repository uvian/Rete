export type EmojiCategoryId =
  | "smileys"
  | "gestures"
  | "office"
  | "symbols"
  | "nature";

export interface EmojiEntry {
  char: string;
  name: string;
  keywords: string[];
  category: EmojiCategoryId;
}

export interface EmojiCategory {
  id: EmojiCategoryId;
  label: string;
}

export const EMOJI_CATEGORIES: EmojiCategory[] = [
  { id: "smileys", label: "表情" },
  { id: "gestures", label: "手势" },
  { id: "office", label: "办公" },
  { id: "symbols", label: "符号" },
  { id: "nature", label: "生活" },
];

/** Six high-frequency Telegram-style quick reaction emojis. */
export const QUICK_REACTION_EMOJIS: string[] = [
  "👍",
  "❤️",
  "😂",
  "😮",
  "🎉",
  "🙏",
];

/** Curated offline Unicode emoji dictionary with Chinese & English keywords. */
export const EMOJI_LIST: EmojiEntry[] = [
  // --- 表情 (Smileys) ---
  { char: "😀", name: "嘿嘿", keywords: ["开心", "微笑", "笑", "happy", "grin"], category: "smileys" },
  { char: "😃", name: "大笑", keywords: ["开心", "高兴", "笑", "smile"], category: "smileys" },
  { char: "😄", name: "笑眼", keywords: ["开心", "哈哈", "愉快", "laugh"], category: "smileys" },
  { char: "😁", name: "露齿笑", keywords: ["嘻嘻", "开心", "得意"], category: "smileys" },
  { char: "😆", name: "哈哈", keywords: ["大笑", "爽朗", "haha"], category: "smileys" },
  { char: "😅", name: "苦笑", keywords: ["汗", "尴尬", "擦汗", "sweat"], category: "smileys" },
  { char: "🤣", name: "笑死", keywords: ["狂笑", "哈哈", "滚地笑", "rofl"], category: "smileys" },
  { char: "😂", name: "笑哭", keywords: ["哈哈", "破涕为笑", "太好笑了", "joy", "lol"], category: "smileys" },
  { char: "🙂", name: "微笑", keywords: ["礼貌", "客气", "好的", "slight"], category: "smileys" },
  { char: "😉", name: "眨眼", keywords: ["调皮", "懂的", "wink"], category: "smileys" },
  { char: "😊", name: "害羞笑", keywords: ["开心", "谢谢", "暖心", "blush"], category: "smileys" },
  { char: "😇", name: "天使", keywords: ["善良", "无辜", "乖"], category: "smileys" },
  { char: "🥰", name: "喜爱", keywords: ["爱心", "幸福", "喜欢", "love"], category: "smileys" },
  { char: "😍", name: "花痴", keywords: ["喜欢", "太棒了", "赞", "heart"], category: "smileys" },
  { char: "🤩", name: "崇拜", keywords: ["星星眼", "惊艳", "厉害", "star"], category: "smileys" },
  { char: "😘", name: "飞吻", keywords: ["么么哒", "亲亲", "kiss"], category: "smileys" },
  { char: "😋", name: "美味", keywords: ["好吃", "馋", "开心", "yum"], category: "smileys" },
  { char: "😜", name: "调皮", keywords: ["吐舌", "开玩笑", "皮"], category: "smileys" },
  { char: "🤪", name: "滑稽", keywords: ["搞笑", "疯了", "皮"], category: "smileys" },
  { char: "🤨", name: "挑眉", keywords: ["怀疑", "疑问", "真的吗"], category: "smileys" },
  { char: "🧐", name: "仔细看", keywords: ["核对", "检查", "审查", "放大镜"], category: "smileys" },
  { char: "🤓", name: "认真", keywords: ["学霸", "眼镜", "技术", "加班"], category: "smileys" },
  { char: "😎", name: "墨镜", keywords: ["酷", "帅", "稳了", "cool"], category: "smileys" },
  { char: "🥳", name: "庆祝", keywords: ["派对", "恭喜", "生日", "party"], category: "smileys" },
  { char: "😏", name: "得意", keywords: ["奸笑", "懂的", "smirk"], category: "smileys" },
  { char: "😒", name: "无语", keywords: ["不爽", "白眼", "嫌弃"], category: "smileys" },
  { char: "😞", name: "失望", keywords: ["难过", "沮丧", "低落"], category: "smileys" },
  { char: "😔", name: "叹气", keywords: ["失落", "抱歉", "sorry"], category: "smileys" },
  { char: "😟", name: "担心", keywords: ["焦虑", "忧虑", "worry"], category: "smileys" },
  { char: "😕", name: "困惑", keywords: ["不懂", "疑惑", "纠结"], category: "smileys" },
  { char: "😣", name: "坚持", keywords: ["难受", "咬牙", "痛苦"], category: "smileys" },
  { char: "😫", name: "疲惫", keywords: ["累", "崩溃", "加班", "tired"], category: "smileys" },
  { char: "🥺", name: "拜托", keywords: ["可怜", "求求", "委屈", "please"], category: "smileys" },
  { char: "😢", name: "流泪", keywords: ["哭", "难过", "伤心", "cry"], category: "smileys" },
  { char: "😭", name: "大哭", keywords: ["呜呜", "痛哭", "感动", "sob"], category: "smileys" },
  { char: "😤", name: "生气", keywords: ["哼", "加油", "拼了"], category: "smileys" },
  { char: "😠", name: "愤怒", keywords: ["生气", "不开心", "angry"], category: "smileys" },
  { char: "🤯", name: "头大", keywords: ["震惊", "炸了", "烧脑", "mindblown"], category: "smileys" },
  { char: "😳", name: "脸红", keywords: ["不好意思", "惊讶", "害羞"], category: "smileys" },
  { char: "🥵", name: "好热", keywords: ["热", "出汗", "辛苦"], category: "smileys" },
  { char: "🥶", name: "好冷", keywords: ["冷", "冻僵"], category: "smileys" },
  { char: "😱", name: "惊吓", keywords: ["天啊", "吓人", "糟糕", "omg"], category: "smileys" },
  { char: "😨", name: "害怕", keywords: ["慌", "紧张", "担心"], category: "smileys" },
  { char: "😰", name: "冷汗", keywords: ["紧张", "慌张", "急"], category: "smileys" },
  { char: "😓", name: "流汗", keywords: ["无奈", "汗", "辛苦"], category: "smileys" },
  { char: "🤗", name: "拥抱", keywords: ["抱抱", "欢迎", "温暖", "hug"], category: "smileys" },
  { char: "🤔", name: "思考", keywords: ["想一想", "琢磨", "疑问", "think"], category: "smileys" },
  { char: "🫢", name: "捂嘴", keywords: ["惊讶", "秘密", "笑"], category: "smileys" },
  { char: "🤭", name: "偷笑", keywords: ["捂嘴笑", "不好意思"], category: "smileys" },
  { char: "🤫", name: "嘘", keywords: ["安静", "保密", "小声", "shh"], category: "smileys" },
  { char: "🤥", name: "说谎", keywords: ["长鼻子", "骗人"], category: "smileys" },
  { char: "😶", name: "沉默", keywords: ["无言", "闭嘴"], category: "smileys" },
  { char: "😐", name: "面无表情", keywords: ["冷漠", "淡定", "无语"], category: "smileys" },
  { char: "😑", name: "无语", keywords: ["一言难尽", "冷漠"], category: "smileys" },
  { char: "😬", name: "呲牙", keywords: ["尴尬", "紧张", "硬着头皮"], category: "smileys" },
  { char: "🙄", name: "翻白眼", keywords: ["无语", "服了", "eyeroll"], category: "smileys" },
  { char: "😯", name: "惊讶", keywords: ["哇", "真的吗", "哦"], category: "smileys" },
  { char: "😮", name: "吃惊", keywords: ["哇", "惊讶", "oh", "wow"], category: "smileys" },
  { char: "😲", name: "震惊", keywords: ["天呐", "意外", "wow"], category: "smileys" },
  { char: "🥱", name: "打哈欠", keywords: ["困", "累", "睡觉"], category: "smileys" },
  { char: "😴", name: "睡觉", keywords: ["晚安", "午休", "困", "sleep"], category: "smileys" },
  { char: "🤤", name: "流口水", keywords: ["馋", "好吃"], category: "smileys" },
  { char: "😵‍💫", name: "晕了", keywords: ["头晕", "看花眼", "忙晕"], category: "smileys" },
  { char: "😷", name: "戴口罩", keywords: ["感冒", "生病", "注意防护"], category: "smileys" },
  { char: "🤒", name: "发烧", keywords: ["生病", "请假", "休息"], category: "smileys" },
  { char: "🤧", name: "打喷嚏", keywords: ["感冒", "保重"], category: "smileys" },
  { char: "🫡", name: "敬礼", keywords: ["收到", "遵命", "好的", "salute", "roger"], category: "smileys" },
  { char: "🫠", name: "融化", keywords: ["累化了", "尴尬", "melt"], category: "smileys" },
  { char: "🫣", name: "偷看", keywords: ["害羞", "不敢看", "peek"], category: "smileys" },

  // --- 手势 (Gestures) ---
  { char: "👍", name: "点赞", keywords: ["赞", "好", "棒", "收到", "同意", "ok", "like", "thumbsup"], category: "gestures" },
  { char: "👎", name: "踩", keywords: ["反对", "不行", "不同意", "thumbsdown"], category: "gestures" },
  { char: "👌", name: "OK", keywords: ["好的", "没问题", "收到", "ok", "done"], category: "gestures" },
  { char: "✌️", name: "耶", keywords: ["胜利", "开心", "成功", "yeah", "peace"], category: "gestures" },
  { char: "🤞", name: "祈祷好运", keywords: ["好运", "加油", "顺利"], category: "gestures" },
  { char: "🤟", name: "爱你", keywords: ["比心", "支持"], category: "gestures" },
  { char: "🤙", name: "六六六", keywords: ["666", "联系", "电话", "厉害"], category: "gestures" },
  { char: "👏", name: "鼓掌", keywords: ["厉害", "恭喜", "欢迎", "赞", "clap"], category: "gestures" },
  { char: "🙌", name: "举手欢呼", keywords: ["太好了", "庆祝", "万岁"], category: "gestures" },
  { char: "👐", name: "摊手", keywords: ["欢迎", "拥抱"], category: "gestures" },
  { char: "🤝", name: "握手", keywords: ["合作", "成交", "同意", "谢谢", "deal"], category: "gestures" },
  { char: "🙏", name: "感谢", keywords: ["谢谢", "拜托", "辛苦了", "多谢", "thanks", "pray"], category: "gestures" },
  { char: "💪", name: "加油", keywords: ["努力", "强", "冲", "给力", "muscle"], category: "gestures" },
  { char: "👊", name: "碰拳", keywords: ["加油", "支持", "哥们", "fist"], category: "gestures" },
  { char: "✊", name: "握拳", keywords: ["加油", "坚持", "必胜"], category: "gestures" },
  { char: "👋", name: "挥手", keywords: ["你好", "再见", "拜拜", "嗨", "hi", "bye"], category: "gestures" },
  { char: "✋", name: "举手", keywords: ["暂停", "我来", "到", "stop"], category: "gestures" },
  { char: "🙋", name: "举手发言", keywords: ["我来", "提问", "报名"], category: "gestures" },
  { char: "🙆", name: "可以", keywords: ["同意", "好的", "ok"], category: "gestures" },
  { char: "🙅", name: "不行", keywords: ["拒绝", "不可以", "no"], category: "gestures" },
  { char: "🙇", name: "鞠躬", keywords: ["感谢", "抱歉", "辛苦", "对不起"], category: "gestures" },
  { char: "🤦", name: "捂脸", keywords: ["无奈", "服了", "尴尬", "facepalm"], category: "gestures" },
  { char: "🤷", name: "耸肩", keywords: ["不知道", "没办法", "随便", "shrug"], category: "gestures" },
  { char: "👀", name: "围观", keywords: ["看", "关注", "留意", "收到", "eyes"], category: "gestures" },
  { char: "🫶", name: "比心", keywords: ["爱心", "感谢", "喜欢", "heart"], category: "gestures" },
  { char: "👆", name: "向上指", keywords: ["上面", "同上", "看上面"], category: "gestures" },
  { char: "👇", name: "向下指", keywords: ["下面", "看下面"], category: "gestures" },
  { char: "👉", name: "向右指", keywords: ["看这里", "右边"], category: "gestures" },
  { char: "👈", name: "向左指", keywords: ["左边"], category: "gestures" },
  { char: "✍️", name: "记录", keywords: ["写", "记下", "签字", "笔记"], category: "gestures" },

  // --- 办公 (Office & Objects) ---
  { char: "🎉", name: "庆祝", keywords: ["撒花", "恭喜", "完成", "上线", "party", "tada"], category: "office" },
  { char: "🎊", name: "礼花", keywords: ["恭喜", "喜庆", "庆祝"], category: "office" },
  { char: "🏆", name: "奖杯", keywords: ["第一", "优秀", "成功", "表彰", "trophy"], category: "office" },
  { char: "🥇", name: "金牌", keywords: ["第一", "冠军", "厉害"], category: "office" },
  { char: "🎯", name: "目标", keywords: ["精准", "达成", "重点", "target"], category: "office" },
  { char: "🚀", name: "火箭", keywords: ["发布", "上线", "加速", "起飞", "rocket"], category: "office" },
  { char: "💡", name: "灵感", keywords: ["主意", "想法", "提示", "idea"], category: "office" },
  { char: "📌", name: "图钉", keywords: ["置顶", "重要", "标记", "pin"], category: "office" },
  { char: "📎", name: "回形针", keywords: ["附件", "文件"], category: "office" },
  { char: "📁", name: "文件夹", keywords: ["目录", "归档", "资料", "folder"], category: "office" },
  { char: "📄", name: "文档", keywords: ["文件", "报告", "材料", "doc"], category: "office" },
  { char: "📊", name: "图表", keywords: ["数据", "统计", "报表", "汇报", "chart"], category: "office" },
  { char: "📈", name: "上升", keywords: ["增长", "进步", "数据", "up"], category: "office" },
  { char: "📋", name: "清单", keywords: ["待办", "纪要", "列表", "checklist"], category: "office" },
  { char: "🗓️", name: "日历", keywords: ["日程", "排期", "会议", "calendar"], category: "office" },
  { char: "⏰", name: "闹钟", keywords: ["提醒", "截止", "时间", "ddl", "alarm"], category: "office" },
  { char: "⏳", name: "沙漏", keywords: ["等待", "进行中", "稍等"], category: "office" },
  { char: "💻", name: "电脑", keywords: ["办公", "开发", "远程", "laptop"], category: "office" },
  { char: "🖥️", name: "台式机", keywords: ["电脑", "工位", "屏幕"], category: "office" },
  { char: "📱", name: "手机", keywords: ["移动端", "电话", "联系"], category: "office" },
  { char: "📞", name: "电话", keywords: ["电联", "语音", "通话", "call"], category: "office" },
  { char: "📧", name: "邮件", keywords: ["邮箱", "发送", "mail"], category: "office" },
  { char: "📦", name: "打包", keywords: ["压缩包", "交付", "快递", "package"], category: "office" },
  { char: "🔧", name: "工具", keywords: ["修复", "调试", "维修", "fix"], category: "office" },
  { char: "⚙️", name: "设置", keywords: ["配置", "系统", "gear"], category: "office" },
  { char: "🔒", name: "锁定", keywords: ["安全", "加密", "保密", "lock"], category: "office" },
  { char: "🔑", name: "钥匙", keywords: ["密钥", "权限", "关键", "key"], category: "office" },
  { char: "🔍", name: "搜索", keywords: ["查找", "排查", "核查", "search"], category: "office" },
  { char: "📣", name: "公告", keywords: ["通知", "广播", "提醒"], category: "office" },
  { char: "🔔", name: "铃铛", keywords: ["提醒", "通知", "bell"], category: "office" },
  { char: "💼", name: "公文包", keywords: ["出差", "办公", "工作", "work"], category: "office" },
  { char: "🎁", name: "礼物", keywords: ["福利", "惊喜", "感谢"], category: "office" },

  // --- 符号 (Symbols & Hearts) ---
  { char: "❤️", name: "红心", keywords: ["爱心", "喜欢", "感谢", "暖心", "heart", "love"], category: "symbols" },
  { char: "🧡", name: "橙心", keywords: ["爱心", "温暖"], category: "symbols" },
  { char: "💛", name: "黄心", keywords: ["爱心", "友谊"], category: "symbols" },
  { char: "💚", name: "绿心", keywords: ["爱心", "健康"], category: "symbols" },
  { char: "💙", name: "蓝心", keywords: ["爱心", "信任"], category: "symbols" },
  { char: "💜", name: "紫心", keywords: ["爱心"], category: "symbols" },
  { char: "💯", name: "满分", keywords: ["100", "完美", "赞", "优秀", "perfect"], category: "symbols" },
  { char: "🔥", name: "火", keywords: ["热门", "给力", "冲", "紧急", "fire", "hot"], category: "symbols" },
  { char: "✨", name: "闪耀", keywords: ["亮点", "新功能", "漂亮", "棒", "sparkle"], category: "symbols" },
  { char: "⭐", name: "星星", keywords: ["收藏", "重点", "优秀", "star"], category: "symbols" },
  { char: "🌟", name: "闪星", keywords: ["优秀", "赞"], category: "symbols" },
  { char: "⚡", name: "闪电", keywords: ["极速", "高效", "快", "zap"], category: "symbols" },
  { char: "✅", name: "已完成", keywords: ["对勾", "收到", "确认", "通过", "ok", "check", "done"], category: "symbols" },
  { char: "☑️", name: "勾选", keywords: ["确认", "已办", "完成"], category: "symbols" },
  { char: "❌", name: "叉号", keywords: ["取消", "错误", "驳回", "不行", "cross"], category: "symbols" },
  { char: "⭕", name: "圆圈", keywords: ["正确", "可以"], category: "symbols" },
  { char: "⚠️", name: "警告", keywords: ["注意", "风险", "提示", "warn"], category: "symbols" },
  { char: "❗", name: "感叹号", keywords: ["重要", "紧急", "注意"], category: "symbols" },
  { char: "❓", name: "问号", keywords: ["疑问", "请问", "问题"], category: "symbols" },
  { char: "➕", name: "加一", keywords: ["+1", "同意", "附议"], category: "symbols" },
  { char: "💬", name: "对话", keywords: ["沟通", "消息", "讨论"], category: "symbols" },
  { char: "💭", name: "想法", keywords: ["思考", "建议"], category: "symbols" },
  { char: "🆗", name: "OK", keywords: ["好的", "收到", "ok"], category: "symbols" },
  { char: "🆕", name: "最新", keywords: ["新版", "更新", "new"], category: "symbols" },
  { char: "🆙", name: "升级", keywords: ["顶", "提升", "up"], category: "symbols" },
  { char: "🔴", name: "红点", keywords: ["紧急", "重要", "标记"], category: "symbols" },
  { char: "🟠", name: "橙点", keywords: ["中等", "提示"], category: "symbols" },
  { char: "🟢", name: "绿点", keywords: ["正常", "在线", "通过"], category: "symbols" },
  { char: "🔵", name: "蓝点", keywords: ["信息", "标记"], category: "symbols" },

  // --- 生活 (Nature, Food & Animals) ---
  { char: "☕", name: "咖啡", keywords: ["提神", "休息", "下午茶", "辛苦", "coffee"], category: "nature" },
  { char: "🍵", name: "茶", keywords: ["喝茶", "休息", "淡定", "tea"], category: "nature" },
  { char: "🧋", name: "奶茶", keywords: ["下午茶", "请客", "开心"], category: "nature" },
  { char: "🍱", name: "盒饭", keywords: ["午饭", "吃饭", "干饭", "lunch"], category: "nature" },
  { char: "🍜", name: "面条", keywords: ["吃饭", "午餐", "晚餐"], category: "nature" },
  { char: "🍔", name: "汉堡", keywords: ["快餐", "午饭"], category: "nature" },
  { char: "🍰", name: "蛋糕", keywords: ["生日", "甜点", "庆祝", "cake"], category: "nature" },
  { char: "🍎", name: "苹果", keywords: ["水果", "平安"], category: "nature" },
  { char: "🍉", name: "西瓜", keywords: ["吃瓜", "夏天", "水果"], category: "nature" },
  { char: "🍻", name: "干杯", keywords: ["聚餐", "庆祝", "辛苦了", "cheers"], category: "nature" },
  { char: "☀️", name: "晴天", keywords: ["太阳", "早安", "好天气", "sun"], category: "nature" },
  { char: "🌤️", name: "多云", keywords: ["天气"], category: "nature" },
  { char: "🌧️", name: "下雨", keywords: ["带伞", "天气", "rain"], category: "nature" },
  { char: "🌙", name: "月亮", keywords: ["晚安", "加班", "夜"], category: "nature" },
  { char: "🌈", name: "彩虹", keywords: ["好运", "开心", "漂亮"], category: "nature" },
  { char: "🌹", name: "玫瑰", keywords: ["感谢", "花", "辛苦了", "rose"], category: "nature" },
  { char: "🌻", name: "向日葵", keywords: ["阳光", "正能量", "花"], category: "nature" },
  { char: "🍀", name: "四叶草", keywords: ["幸运", "好运", "顺利", "luck"], category: "nature" },
  { char: "🐱", name: "小猫", keywords: ["猫", "可爱", "cat"], category: "nature" },
  { char: "🐶", name: "小狗", keywords: ["狗", "旺", "dog"], category: "nature" },
  { char: "🐼", name: "熊猫", keywords: ["可爱", "国宝", "黑眼圈", "panda"], category: "nature" },
  { char: "🦊", name: "狐狸", keywords: ["机灵", "聪明"], category: "nature" },
  { char: "🐸", name: "青蛙", keywords: ["蛙", "搞笑"], category: "nature" },
  { char: "🐟", name: "摸鱼", keywords: ["鱼", "休息", "fish"], category: "nature" },
];

const RECENT_EMOJIS_STORAGE_KEY = "limes.desktop.recent_emojis";
const MAX_RECENT_EMOJIS = 16;

export function loadRecentEmojis(): string[] {
  try {
    const raw = localStorage.getItem(RECENT_EMOJIS_STORAGE_KEY);
    if (!raw) return ["👍", "👌", "🎉", "🙏", "❤️", "😂", "🤝", "✅"];
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      return parsed
        .filter((x): x is string => typeof x === "string" && x.trim().length > 0)
        .slice(0, MAX_RECENT_EMOJIS);
    }
  } catch {
    // Ignore storage error
  }
  return ["👍", "👌", "🎉", "🙏", "❤️", "😂", "🤝", "✅"];
}

export function recordRecentEmoji(emoji: string): string[] {
  const clean = emoji.trim();
  if (!clean) return loadRecentEmojis();
  const prev = loadRecentEmojis();
  const next = [clean, ...prev.filter((item) => item !== clean)].slice(
    0,
    MAX_RECENT_EMOJIS,
  );
  try {
    localStorage.setItem(RECENT_EMOJIS_STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage error
  }
  return next;
}

export function searchOfflineEmojis(query: string): EmojiEntry[] {
  const q = query.trim().toLowerCase();
  if (!q) return EMOJI_LIST;
  return EMOJI_LIST.filter(
    (entry) =>
      entry.char === q ||
      entry.name.toLowerCase().includes(q) ||
      entry.keywords.some((kw) => kw.toLowerCase().includes(q)),
  );
}
