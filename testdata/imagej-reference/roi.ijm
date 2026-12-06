args = split(getArgument(), ",");
x = parseInt(args[0]);
y = parseInt(args[1]);
w = parseInt(args[2]);
h = parseInt(args[3]);
makeRectangle(x, y, w, h);
if (args.length == 6)
    setMinAndMax(parseInt(args[4]), parseInt(args[5]));
getRawStatistics(count, mean, low, high, std, histogram);
sum = 0;
for (i = 0; i < histogram.length; i++)
    sum += i * histogram[i];
getStatistics(area, calibratedMean);
getMinAndMax(black, white);
return d2s(count, 0) + "," + d2s(sum, 0) + "," + d2s(mean, 12)
    + "," + d2s(calibratedMean, 12) + "," + d2s(black, 0) + "," + d2s(white, 0);
