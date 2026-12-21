# 社区场地数据来源

`tracks.json` 收录了 157 块操场（46 所学校），统一为 WGS-84 坐标下的标准跑道几何（中心点、直道朝向、直道长度、弯道半径）。原始数据为一圈坐标点，本仓库用 `tracks.fit_stadium()` 拟合成标准跑道，并逐一叠加在 Esri 卫星图上核对过位置。

| 来源 | 许可 | 收录 | 说明 |
|---|---|---|---|
| [jhy354/RealRunUSB](https://github.com/jhy354/RealRunUSB) `routes/` | 代码 GPL-3.0；路线数据来自 OpenStreetMap（ODbL 1.0） | 148 块，39 所学校 | `catalog.json` 中标为「轮廓估算」的 79 块在本文件中带 `"accuracy": "estimated"`，建议使用前在编辑器里核对。南开八里台、浙大海宁两块原文件未注明坐标系，经卫星图核对为 BD-09，已转换。 |
| [Alore111/unirun-web](https://github.com/Alore111/unirun-web) `app/src/assets/maps/` | 未声明许可 | 7 块 | 成信大航空港（两块）、成信大龙泉驿、成都中医药温江、广安职院、四川邮电职院、唐山工业职大。原为 GCJ-02，已转换。 |
| [a28638296-hub/budao-lepao-assistant](https://github.com/a28638296-hub/budao-lepao-assistant) | MIT | 1 块 | 南宁学院田径场。 |
| 本项目作者实测 | 与本仓库相同 | 1 块 | 阿坝师范学院水磨校区。 |

## 许可

源自 OpenStreetMap 的数据 © OpenStreetMap 贡献者，按 [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/) 提供；对这部分数据的再分发须保留署名，并以 ODbL 共享。

来自未声明许可仓库的条目仅包含操场的地理位置与尺寸（客观事实）。如原作者不希望被收录，请提 issue，会尽快移除。

## 贡献新场地

最省事的方式：在 CampusRun 的「我的场地」里点「···」→「贡献到社区…」，浏览器会打开一个预填好的 issue，确认后提交即可。机器人（`.github/workflows/community-track.yml`）会检查数据（一圈长度、位置、是否和已有场地重合），通过后自动开 PR，合并后下个版本就能搜到。

也可以手动提 PR，把条目加入 `tracks.json`。条目格式：

```json
{
  "id": "c1a2b3c4",
  "name": "学校全称",
  "campus": "校区（可空）",
  "geometry": {"type": "stadium", "center": [纬度, 经度], "heading": 0, "straight": 84.39, "radius": 36.8}
}
```

坐标一律为 WGS-84；`heading` 为直道方向（度，正北为 0，顺时针）。
